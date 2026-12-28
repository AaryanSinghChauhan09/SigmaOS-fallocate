// SPDX-License-Identifier: GPL-3.0-or-later
//! fallocate — preallocate or deallocate file space.
//!
//! Faithful port of util-linux `fallocate(1)` semantics:
//!
//! - `ul_parse_size` number parser: `strtoumax` base-0 (octal `010`,
//!   hex `0x10`), `K/M/G/T/P/E/Z/Y` (+lowercase) 1024-suffixes,
//!   `KB`-style 1000-suffixes, `KiB`-style explicit-1024 suffixes,
//!   decimal fractions (`1.5M`), overflow → invalid
//! - mode flags `FALLOC_FL_{KEEP_SIZE,PUNCH_HOLE,COLLAPSE_RANGE,
//!   ZERO_RANGE,INSERT_RANGE}` with the reference's two-group
//!   mutual-exclusion matrix
//! - `-d/--dig-holes` SEEK_DATA/SEEK_HOLE scan punching zero runs
//! - `-x/--posix` → `posix_fallocate(3)`
//! - `size_to_human_string` verbose formatting (`8 KiB (8192 bytes)`)

use std::ffi::CString;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::io::RawFd;

/// `FALLOC_FL_KEEP_SIZE`.
pub const FL_KEEP_SIZE: i32 = 0x1;
/// `FALLOC_FL_PUNCH_HOLE`.
pub const FL_PUNCH_HOLE: i32 = 0x2;
/// `FALLOC_FL_COLLAPSE_RANGE`.
pub const FL_COLLAPSE_RANGE: i32 = 0x8;
/// `FALLOC_FL_ZERO_RANGE`.
pub const FL_ZERO_RANGE: i32 = 0x10;
/// `FALLOC_FL_INSERT_RANGE`.
pub const FL_INSERT_RANGE: i32 = 0x20;

/// C-locale `isspace`.
fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// `strtoumax` base-0 scan: skips whitespace, optional `+`, `0x`/`0X`
/// hex, leading-`0` octal, else decimal. Returns `(value, end_index)`
/// or `None` on no digits / overflow (ERANGE → parse error upstream).
fn scan_number(b: &[u8], mut i: usize) -> Option<(u64, usize)> {
    while i < b.len() && is_space(b[i]) {
        i += 1;
    }
    if i < b.len() && b[i] == b'+' {
        i += 1;
    }
    let (radix, ds) = if b.get(i) == Some(&b'0') && matches!(b.get(i + 1), Some(b'x') | Some(b'X'))
    {
        // hex only when at least one hex digit follows 0x; otherwise
        // strtoumax consumes just "0" and 'x' becomes the suffix
        let mut j = i + 2;
        let mut any = false;
        while j < b.len() && b[j].is_ascii_hexdigit() {
            any = true;
            j += 1;
        }
        if any {
            (16, i + 2)
        } else {
            (10, i)
        }
    } else if b.get(i) == Some(&b'0') {
        (8, i)
    } else {
        (10, i)
    };
    let mut j = ds;
    let mut v: u64 = 0;
    let mut any = false;
    while j < b.len() {
        match (b[j] as char).to_digit(radix) {
            Some(d) => {
                v = v.checked_mul(radix as u64)?.checked_add(d as u64)?;
                any = true;
                j += 1;
            }
            None => break,
        }
    }
    if !any {
        return None;
    }
    Some((v, j))
}

/// Full `ul_parse_size` port. Returns `None` on any parse error.
pub fn parse_size(s: &str) -> Option<u64> {
    // C rejects a leading '-' (after whitespace) before strtoumax.
    let t = s.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '\u{b}');
    if t.starts_with('-') {
        return None;
    }
    let b = s.as_bytes();
    let (mut x, mut p) = scan_number(b, 0)?;
    if p >= b.len() {
        return Some(x);
    }

    let suf = b"KMGTPEZY";
    let suf2 = b"kmgtpezy";
    let mut frac: u64 = 0;
    let mut frac_zeros = 0usize;
    let mut base: u64 = 1024;

    let pwr: u32 = loop {
        if p >= b.len() {
            return None;
        }
        // C: base selection falls through to the suffix-letter lookup;
        // only a decimal point diverts to another check_suffix pass.
        if b.get(p + 1) == Some(&b'i')
            && matches!(b.get(p + 2), Some(b'B') | Some(b'b'))
            && b.get(p + 3).is_none()
        {
            base = 1024; // XiB
        } else if matches!(b.get(p + 1), Some(b'B') | Some(b'b')) && b.get(p + 2).is_none() {
            base = 1000; // XB
        } else if b.get(p + 1).is_some() {
            // more chars after the suffix letter: only '.' allowed
            if frac == 0 && b[p] == b'.' {
                let mut f = p + 1;
                while f < b.len() && b[f] == b'0' {
                    frac_zeros += 1;
                    f += 1;
                }
                if f < b.len() && b[f].is_ascii_digit() {
                    let (fv, fe) = scan_number(b, f)?;
                    frac = fv;
                    f = fe;
                }
                p = f;
                if frac != 0 && p >= b.len() {
                    return None; // fraction without suffix
                }
                continue;
            }
            return None; // unexpected suffix
        }
        // single-char suffix letter at p (end of string or XB/XiB head)
        let c = b[p];
        let pwr = suf
            .iter()
            .position(|&k| k == c)
            .or_else(|| suf2.iter().position(|&k| k == c))?;
        break pwr as u32 + 1;
    };
    let _ = p;

    // scale x by base^pwr; overflow → error
    for _ in 0..pwr {
        if u64::MAX / base < x {
            return None;
        }
        x *= base;
    }

    if frac != 0 && pwr != 0 {
        let mut frac_base: u64 = 1;
        for _ in 0..pwr {
            if u64::MAX / base < frac_base {
                break; // C ignores do_scale_by_power's error here
            }
            frac_base *= base;
        }
        let mut frac_div: u64 = 10;
        let mut frac_poz: u64 = 1;
        while frac_div < frac {
            if frac_div <= u64::MAX / 10 {
                frac_div *= 10;
            } else {
                frac /= 10;
            }
        }
        for _ in 0..frac_zeros {
            if frac_div <= u64::MAX / 10 {
                frac_div *= 10;
            } else {
                frac /= 10;
            }
        }
        loop {
            let seg = frac % 10;
            let seg_div = frac_div / frac_poz;
            frac /= 10;
            frac_poz = frac_poz.wrapping_mul(10);
            if seg != 0 && seg_div / seg != 0 {
                x = x.wrapping_add(frac_base / (seg_div / seg));
            }
            if frac == 0 {
                break;
            }
        }
    }
    Some(x)
}

/// `size_to_human_string(SIZE_SUFFIX_3LETTER | SIZE_SUFFIX_SPACE)`.
pub fn human_size(bytes: u64) -> String {
    const LETTERS: &[u8] = b"BKMGTPE";
    // get_exp: largest shft in 10..=60 step 10 where bytes >= 1<<shft
    let mut exp: u32 = 60;
    for shft in (10..=60).step_by(10) {
        if bytes < (1u64 << shft) {
            exp = shft - 10;
            break;
        }
    }
    let c = LETTERS[(exp / 10) as usize] as char;
    let mut dec: u64 = if exp == 0 {
        bytes
    } else {
        bytes / (1u64 << exp)
    };
    let mut frac: u64 = if exp == 0 { 0 } else { bytes % (1u64 << exp) };
    let suffix = if c == 'B' {
        " B".to_string()
    } else {
        format!(" {c}iB")
    };
    if frac != 0 {
        if frac >= u64::MAX / 1000 {
            frac = ((frac / 1024) * 1000) / (1u64 << (exp - 10));
        } else {
            frac = (frac * 1000) / (1u64 << exp);
        }
        // no SIZE_DECIMAL_2DIGITS → keep one decimal digit
        frac = ((frac + 50) / 100) * 10;
        if frac == 100 {
            dec += 1;
            frac = 0;
        }
    }
    if frac != 0 {
        let core = format!("{dec}.{frac:02}");
        let core = core.strip_suffix('0').unwrap_or(&core);
        format!("{core}{suffix}")
    } else {
        format!("{dec}{suffix}")
    }
}

/// `fallocate(2)` wrapper returning io::Result.
pub fn sys_fallocate(fd: RawFd, mode: i32, offset: i64, len: i64) -> io::Result<()> {
    let rc = unsafe { libc::fallocate(fd, mode, offset, len) };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// `posix_fallocate(3)` wrapper.
pub fn sys_posix_fallocate(fd: RawFd, offset: i64, len: i64) -> io::Result<()> {
    let rc = unsafe { libc::posix_fallocate(fd, offset, len) };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(rc))
    }
}

/// Map a fallocate failure to the reference's exit path message.
/// Returns `(message, use_errno)` — caller prints `fallocate: msg[: err]`.
pub fn falloc_err(mode: i32, e: &io::Error) -> String {
    let en = e.raw_os_error().unwrap_or(0);
    if (mode & FL_KEEP_SIZE) != 0 && en == libc::EOPNOTSUPP {
        "fallocate failed: keep size mode is unsupported".to_string()
    } else {
        format!("fallocate failed: {}", errno_str(en))
    }
}

/// Bare strerror text (no `(os error N)` suffix).
pub fn errno_str(e: i32) -> String {
    if e == 0 {
        return String::new();
    }
    let s = unsafe {
        let p = libc::strerror(e);
        if p.is_null() {
            return format!("Unknown error {e}");
        }
        std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
    };
    s
}

/// Open flags/mode for the target file. O_CREAT only for the default
/// allocation mode (not dig, no mode flags).
pub fn open_flags(dig: bool, mode: i32) -> i32 {
    let mut f = libc::O_RDWR;
    if !dig && mode == 0 {
        f |= libc::O_CREAT;
    }
    f
}

/// `dig_holes` port: scan [file_off, file_off+len) data extents and
/// punch runs of all-zero blocks. `len == 0` → whole file.
pub fn dig_holes(fd: RawFd, filename: &str, file_off: i64, len: i64) -> io::Result<u64> {
    let file_end: i64 = if len != 0 { file_off + len } else { 0 };
    let mut hole_start: i64 = 0;
    let mut hole_sz: i64 = 0;
    let mut ct: u64 = 0;

    let st = unsafe {
        let mut st: libc::stat = std::mem::zeroed();
        if libc::fstat(fd, &mut st) != 0 {
            return Err(io::Error::last_os_error());
        }
        st
    };
    let bufsz = st.st_blksize.max(1) as usize;

    if unsafe { libc::lseek(fd, file_off, libc::SEEK_SET) } < 0 {
        return Err(io::Error::last_os_error());
    }

    let mut buf = vec![0u8; bufsz];
    let mut file_off = file_off;
    while file_end == 0 || file_off < file_end {
        // Detect data area (skip holes)
        let doff = unsafe { libc::lseek(fd, file_off, libc::SEEK_DATA) };
        let errno = io::Error::last_os_error().raw_os_error().unwrap_or(0);
        if (doff == -1 && errno == libc::ENXIO) || (file_end != 0 && doff >= file_end) {
            break;
        }
        let mut end = unsafe { libc::lseek(fd, doff, libc::SEEK_HOLE) };
        if file_end != 0 && end > file_end {
            end = file_end;
        }
        if doff < 0 || end < 0 {
            break;
        }
        let mut off = doff;
        while off < end {
            let mut rsz = unsafe {
                libc::pread(fd, buf.as_mut_ptr() as *mut libc::c_void, bufsz, off) as i64
            };
            if rsz < 0 {
                return Err(io::Error::last_os_error());
            }
            if end != 0 && rsz > 0 && off > end - rsz {
                rsz = end - off;
            }
            if rsz <= 0 {
                break;
            }
            let all_zero = buf[..rsz as usize].iter().all(|&b| b == 0);
            if all_zero {
                if hole_sz == 0 {
                    hole_start = off;
                }
                hole_sz += rsz;
            } else if hole_sz != 0 {
                sys_fallocate(fd, FL_PUNCH_HOLE | FL_KEEP_SIZE, hole_start, hole_sz)?;
                ct += hole_sz as u64;
                hole_sz = 0;
                hole_start = 0;
            }
            off += rsz;
        }
        if hole_sz != 0 {
            let mut alloc_sz = hole_sz;
            if off >= end {
                alloc_sz += st.st_blksize;
            }
            sys_fallocate(fd, FL_PUNCH_HOLE | FL_KEEP_SIZE, hole_start, alloc_sz)?;
            ct += hole_sz as u64;
            // NB: reference does not reset hole_sz/hole_start here.
        }
        file_off = off;
    }
    let _ = filename;
    Ok(ct)
}

/// `cvtnum` — parse to loff_t; error → -1.
pub fn cvtnum(s: &str) -> i64 {
    match parse_size(s) {
        Some(v) => v as i64,
        None => -1,
    }
}

/// CStr from an OS string for open(2).
pub fn os_cstring(path: &std::path::Path) -> CString {
    CString::new(path.as_os_str().as_bytes()).unwrap_or_default()
}

/// Open the target file with the reference's flag/mode logic.
pub fn open_target(path: &std::path::Path, flags: i32) -> io::Result<RawFd> {
    let c = os_cstring(path);
    let fd = unsafe { libc::open(c.as_ptr(), flags | libc::O_CLOEXEC, 0o666) };
    if fd < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(fd)
    }
}

/// close(2) wrapper.
pub fn close_fd(fd: RawFd) -> io::Result<()> {
    if unsafe { libc::close(fd) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_plain_bytes() {
        assert_eq!(parse_size("4096"), Some(4096));
        assert_eq!(parse_size("0"), Some(0));
    }

    #[test]
    fn parse_base0_octal_hex() {
        assert_eq!(parse_size("010"), Some(8));
        assert_eq!(parse_size("0x10"), Some(16));
        assert_eq!(parse_size("0XFF"), Some(255));
        assert_eq!(parse_size("08"), None); // '8' is a suffix → invalid
    }

    #[test]
    fn parse_suffixes() {
        assert_eq!(parse_size("1K"), Some(1024));
        assert_eq!(parse_size("1k"), Some(1024));
        assert_eq!(parse_size("1KB"), Some(1000));
        assert_eq!(parse_size("1KiB"), Some(1024));
        assert_eq!(parse_size("1Kib"), Some(1024));
        assert_eq!(parse_size("1M"), Some(1024 * 1024));
        assert_eq!(parse_size("1MB"), Some(1_000_000));
        assert_eq!(parse_size("2G"), Some(2 * 1024 * 1024 * 1024));
    }

    #[test]
    fn parse_decimals() {
        assert_eq!(parse_size("1.5M"), Some(1572864));
        assert_eq!(parse_size("1.M"), Some(1024 * 1024));
        assert_eq!(parse_size("1.0.5M"), Some(1101004));
        assert_eq!(parse_size("0.5M"), Some(524288));
        assert_eq!(parse_size("1.5"), None); // frac without suffix
        assert_eq!(parse_size(".5M"), None);
        assert_eq!(parse_size("1.5.5M"), None);
    }

    #[test]
    fn parse_rejects() {
        assert_eq!(parse_size(""), None);
        assert_eq!(parse_size("-5"), None);
        assert_eq!(parse_size("abc"), None);
        assert_eq!(parse_size("1x"), None);
        assert_eq!(parse_size("1KK"), None);
        assert_eq!(parse_size("99999999999999999999"), None);
        assert_eq!(parse_size("+"), None);
        assert_eq!(parse_size(" "), None);
    }

    #[test]
    fn parse_whitespace_and_sign() {
        assert_eq!(parse_size("  4K"), Some(4096));
        assert_eq!(parse_size("+4K"), Some(4096));
    }

    #[test]
    fn human_sizes() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(8192), "8 KiB");
        assert_eq!(human_size(1536), "1.5 KiB");
        assert_eq!(human_size(1048575), "1024 KiB"); // no promotion quirk
        assert_eq!(human_size(1048576), "1 MiB");
        assert_eq!(human_size(1000), "1000 B");
    }

    #[test]
    fn cvtnum_wraps_to_i64() {
        assert_eq!(cvtnum("4096"), 4096);
        assert_eq!(cvtnum("abc"), -1);
        assert_eq!(cvtnum("18446744073709551614"), -2);
    }

    #[test]
    fn open_flags_creat_only_default() {
        assert_ne!(open_flags(false, 0) & libc::O_CREAT, 0);
        assert_eq!(open_flags(false, FL_KEEP_SIZE) & libc::O_CREAT, 0);
        assert_eq!(open_flags(true, 0) & libc::O_CREAT, 0);
    }

    #[test]
    fn dig_holes_empty_file() {
        let path = std::env::temp_dir().join(format!("fa-test-{}", std::process::id()));
        std::fs::write(&path, b"").unwrap();
        let fd = open_target(&path, libc::O_RDWR).unwrap();
        let ct = dig_holes(fd, "t", 0, 0).unwrap();
        close_fd(fd).unwrap();
        std::fs::remove_file(&path).ok();
        assert_eq!(ct, 0);
    }

    #[test]
    fn dig_holes_punches_zero_run() {
        let path = std::env::temp_dir().join(format!("fa-test2-{}", std::process::id()));
        // 8KiB: 4KiB random + 4KiB zeros
        let mut data = vec![0xABu8; 4096];
        data.extend(std::iter::repeat(0u8).take(4096));
        std::fs::write(&path, &data).unwrap();
        let fd = open_target(&path, libc::O_RDWR).unwrap();
        let ct = dig_holes(fd, "t", 0, 0).unwrap();
        close_fd(fd).unwrap();
        let after = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).ok();
        assert_eq!(ct, 4096);
        assert_eq!(after, data);
    }

    #[test]
    fn sys_fallocate_allocates() {
        let path = std::env::temp_dir().join(format!("fa-test3-{}", std::process::id()));
        std::fs::write(&path, b"").unwrap();
        let fd = open_target(&path, libc::O_RDWR).unwrap();
        sys_fallocate(fd, 0, 0, 8192).unwrap();
        close_fd(fd).unwrap();
        let md = std::fs::metadata(&path).unwrap();
        std::fs::remove_file(&path).ok();
        assert_eq!(md.len(), 8192);
    }
}
