// SPDX-License-Identifier: GPL-3.0-or-later
//! fallocate — preallocate or deallocate file space.
//! Port of util-linux `fallocate(1)`.

#![forbid(unsafe_code)]

use sigmaos_fallocate::{
    close_fd, cvtnum, dig_holes, errno_str, falloc_err, human_size, open_flags, open_target,
    sys_fallocate, sys_posix_fallocate, FL_COLLAPSE_RANGE, FL_INSERT_RANGE, FL_KEEP_SIZE,
    FL_PUNCH_HOLE, FL_ZERO_RANGE,
};
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "\
\nUsage:
 fallocate [options] <filename>

Preallocate space to, or deallocate space from a file.

Options:
 -c, --collapse-range remove a range from the file
 -d, --dig-holes      detect zeroes and replace with holes
 -i, --insert-range   insert a hole at range, shifting existing data
 -l, --length <num>   length for range operations, in bytes
 -n, --keep-size      maintain the apparent size of the file
 -o, --offset <num>   offset for range operations, in bytes
 -p, --punch-hole     replace a range with a hole (implies -n)
 -z, --zero-range     zero and ensure allocation of a range
 -x, --posix          use posix_fallocate(3) instead of fallocate(2)
 -v, --verbose        verbose mode

 -h, --help           display this help
 -V, --version        display version

Arguments:
 Values for <num> may be followed by a suffix: KiB, MiB,
 GiB, TiB, PiB, EiB, ZiB, or YiB (where the \"iB\" is optional).

For more details see fallocate(1).
";

const VERSION: &str = "fallocate from util-linux 2.41.3";

/// Long option table (name, has_arg, val).
struct LongOpt {
    name: &'static str,
    has_arg: bool,
    val: char,
}

const LONGOPTS: &[LongOpt] = &[
    LongOpt {
        name: "help",
        has_arg: false,
        val: 'h',
    },
    LongOpt {
        name: "version",
        has_arg: false,
        val: 'V',
    },
    LongOpt {
        name: "keep-size",
        has_arg: false,
        val: 'n',
    },
    LongOpt {
        name: "punch-hole",
        has_arg: false,
        val: 'p',
    },
    LongOpt {
        name: "collapse-range",
        has_arg: false,
        val: 'c',
    },
    LongOpt {
        name: "dig-holes",
        has_arg: false,
        val: 'd',
    },
    LongOpt {
        name: "insert-range",
        has_arg: false,
        val: 'i',
    },
    LongOpt {
        name: "zero-range",
        has_arg: false,
        val: 'z',
    },
    LongOpt {
        name: "offset",
        has_arg: true,
        val: 'o',
    },
    LongOpt {
        name: "length",
        has_arg: true,
        val: 'l',
    },
    LongOpt {
        name: "posix",
        has_arg: false,
        val: 'x',
    },
    LongOpt {
        name: "verbose",
        has_arg: false,
        val: 'v',
    },
];

/// ul_excl_t groups (ASCII order): mode ops, then mode+n/c/i/x.
const EXCL: [&[u8]; 2] = [b"cdipxz", b"cinx"];

fn long_name(c: u8) -> &'static str {
    match c {
        b'c' => "collapse-range",
        b'd' => "dig-holes",
        b'i' => "insert-range",
        b'p' => "punch-hole",
        b'x' => "posix",
        b'z' => "zero-range",
        b'n' => "keep-size",
        _ => "",
    }
}

struct Opts {
    mode: i32,
    dig: bool,
    posix: bool,
    verbose: bool,
    length: i64, // -2 sentinel = unspecified
    offset: i64,
    operands: Vec<String>,
}

/// `err_exclusive_options` port. Returns Err(message) on conflict.
fn check_excl(c: u8, status: &mut [i32; 2]) -> Result<(), String> {
    for (e, row) in EXCL.iter().enumerate() {
        if row[0] == 0 || row[0] > c {
            continue;
        }
        for &m in row.iter() {
            if m == 0 || m > c {
                break;
            }
            if m != c {
                continue;
            }
            if status[e] == 0 {
                status[e] = c as i32;
            } else if status[e] != c as i32 {
                let names: Vec<String> = row
                    .iter()
                    .filter(|&&m| m != 0)
                    .map(|&m| format!(" --{}", long_name(m)))
                    .collect();
                return Err(format!("mutually exclusive arguments:{}", names.concat()));
            }
            break;
        }
    }
    Ok(())
}

fn errtryhelp(msg: String) -> ExitCode {
    eprintln!("fallocate: {msg}");
    eprintln!("Try 'fallocate --help' for more information.");
    ExitCode::from(1)
}

fn errx(msg: String) -> ExitCode {
    eprintln!("fallocate: {msg}");
    ExitCode::from(1)
}

/// Resolve a long option name (exact or unique prefix).
/// Returns (index, ambiguous_names).
fn resolve_long(name: &str) -> Result<usize, Vec<&'static str>> {
    if let Some(i) = LONGOPTS.iter().position(|o| o.name == name) {
        return Ok(i);
    }
    let matches: Vec<usize> = LONGOPTS
        .iter()
        .enumerate()
        .filter(|(_, o)| o.name.starts_with(name))
        .map(|(i, _)| i)
        .collect();
    match matches.len() {
        1 => Ok(matches[0]),
        0 => Err(vec![]),
        _ => Err(matches.iter().map(|&i| LONGOPTS[i].name).collect()),
    }
}

/// Parse argv with GNU getopt_long permutation semantics.
fn parse(args: &[String]) -> Result<Opts, ExitCode> {
    let mut o = Opts {
        mode: 0,
        dig: false,
        posix: false,
        verbose: false,
        length: -2,
        offset: 0,
        operands: Vec::new(),
    };
    let mut excl_st = [0i32; 2];
    let mut i = 0;
    let mut no_more_opts = false;
    while i < args.len() {
        let a = &args[i];
        if no_more_opts || !a.starts_with('-') || a == "-" {
            o.operands.push(a.clone());
            i += 1;
            continue;
        }
        if a == "--" {
            no_more_opts = true;
            i += 1;
            continue;
        }
        if let Some(long) = a.strip_prefix("--") {
            let (name, attached) = match long.split_once('=') {
                Some((n, v)) => (n, Some(v.to_string())),
                None => (long, None),
            };
            let idx = match resolve_long(name) {
                Ok(i) => i,
                Err(names) if names.is_empty() => {
                    return Err(errtryhelp(format!("unrecognized option '--{name}'")));
                }
                Err(names) => {
                    let poss: Vec<String> = names.iter().map(|n| format!("'--{n}'")).collect();
                    return Err(errtryhelp(format!(
                        "option '--{name}' is ambiguous; possibilities: {}",
                        poss.join(" ")
                    )));
                }
            };
            let opt = &LONGOPTS[idx];
            let arg = if opt.has_arg {
                match attached {
                    Some(v) => Some(v),
                    None => {
                        i += 1;
                        if i >= args.len() {
                            return Err(errtryhelp(format!(
                                "option '--{}' requires an argument",
                                opt.name
                            )));
                        }
                        Some(args[i].clone())
                    }
                }
            } else {
                if attached.is_some() {
                    return Err(errtryhelp(format!(
                        "option '--{}' doesn't allow an argument",
                        opt.name
                    )));
                }
                None
            };
            apply_opt(&mut o, &mut excl_st, opt.val as u8, arg)?;
        } else {
            // short cluster; required-arg opts consume the rest
            let chars: Vec<char> = a[1..].chars().collect();
            let mut j = 0;
            while j < chars.len() {
                let ch = chars[j];
                let cb = ch as u8;
                if !matches!(
                    ch,
                    'h' | 'V' | 'n' | 'c' | 'p' | 'd' | 'i' | 'z' | 'x' | 'v' | 'l' | 'o'
                ) {
                    return Err(errtryhelp(format!("invalid option -- '{ch}'")));
                }
                if matches!(ch, 'l' | 'o') {
                    // required argument: rest of cluster or next argv
                    let rest: String = chars[j + 1..].iter().collect();
                    let v = if !rest.is_empty() {
                        rest
                    } else {
                        i += 1;
                        if i >= args.len() {
                            return Err(errtryhelp(format!(
                                "option requires an argument -- '{ch}'"
                            )));
                        }
                        args[i].clone()
                    };
                    apply_opt(&mut o, &mut excl_st, cb, Some(v))?;
                    j = chars.len();
                } else {
                    apply_opt(&mut o, &mut excl_st, cb, None)?;
                    j += 1;
                }
            }
        }
        i += 1;
    }
    Ok(o)
}

fn apply_opt(
    o: &mut Opts,
    excl_st: &mut [i32; 2],
    c: u8,
    arg: Option<String>,
) -> Result<(), ExitCode> {
    if let Err(m) = check_excl(c, excl_st) {
        return Err(errx(m));
    }
    match c {
        b'c' => o.mode |= FL_COLLAPSE_RANGE,
        b'd' => o.dig = true,
        b'i' => o.mode |= FL_INSERT_RANGE,
        b'l' => o.length = cvtnum(arg.as_deref().unwrap_or("")),
        b'n' => o.mode |= FL_KEEP_SIZE,
        b'o' => o.offset = cvtnum(arg.as_deref().unwrap_or("")),
        b'p' => o.mode |= FL_PUNCH_HOLE | FL_KEEP_SIZE,
        b'z' => o.mode |= FL_ZERO_RANGE,
        b'x' => o.posix = true,
        b'v' => o.verbose = true,
        b'h' => {
            print!("{USAGE}");
            let _ = std::io::stdout().flush();
            std::process::exit(0);
        }
        b'V' => {
            println!("{VERSION}");
            std::process::exit(0);
        }
        _ => unreachable!(),
    }
    Ok(())
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut o = match parse(&argv) {
        Ok(o) => o,
        Err(code) => return code,
    };

    if o.operands.is_empty() {
        return errx("no filename specified".to_string());
    }
    let filename = o.operands.remove(0);
    if !o.operands.is_empty() {
        return errx("unexpected number of arguments".to_string());
    }

    if o.dig {
        if o.length == -2 {
            o.length = 0;
        }
        if o.length < 0 {
            return errx("invalid length value specified".to_string());
        }
    } else {
        if o.length == -2 {
            return errx("no length argument specified".to_string());
        }
        if o.length <= 0 {
            return errx("invalid length value specified".to_string());
        }
    }
    if o.offset < 0 {
        return errx("invalid offset value specified".to_string());
    }

    let fd = match open_target(Path::new(&filename), open_flags(o.dig, o.mode)) {
        Ok(fd) => fd,
        Err(e) => {
            return errx(format!(
                "cannot open {filename}: {}",
                errno_str(e.raw_os_error().unwrap_or(0))
            ));
        }
    };

    let result: Result<(), String> = (|| {
        if o.dig {
            match dig_holes(fd, &filename, o.offset, o.length) {
                Ok(ct) => {
                    if o.verbose {
                        println!(
                            "{filename}: {} ({} bytes) converted to sparse holes.",
                            human_size(ct),
                            ct
                        );
                    }
                }
                Err(e) => {
                    let en = e.raw_os_error().unwrap_or(0);
                    return Err(falloc_err(
                        FL_PUNCH_HOLE | FL_KEEP_SIZE,
                        &io::Error::from_raw_os_error(en),
                    ));
                }
            }
        } else {
            let r = if o.posix {
                sys_posix_fallocate(fd, o.offset, o.length)
            } else {
                sys_fallocate(fd, o.mode, o.offset, o.length)
            };
            if let Err(e) = r {
                return Err(falloc_err(o.mode, &e));
            }
            if o.verbose {
                let verb = if o.mode & FL_PUNCH_HOLE != 0 {
                    "hole created."
                } else if o.mode & FL_COLLAPSE_RANGE != 0 {
                    "removed."
                } else if o.mode & FL_INSERT_RANGE != 0 {
                    "inserted."
                } else if o.mode & FL_ZERO_RANGE != 0 {
                    "zeroed."
                } else {
                    "allocated."
                };
                println!(
                    "{filename}: {} ({} bytes) {verb}",
                    human_size(o.length as u64),
                    o.length
                );
            }
        }
        Ok(())
    })();

    let close_result = close_fd(fd);

    match result {
        Ok(()) => {
            if let Err(e) = close_result {
                return errx(format!(
                    "write failed: {}: {}",
                    filename,
                    errno_str(e.raw_os_error().unwrap_or(0))
                ));
            }
            ExitCode::from(0)
        }
        Err(m) => {
            // err() style: message already contains strerror text
            eprintln!("fallocate: {m}");
            ExitCode::from(1)
        }
    }
}
