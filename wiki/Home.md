# SigmaOS-fallocate

Preallocate or deallocate file space: fallocate(2)/posix_fallocate modes, punch/zero/insert/collapse ranges, dig-holes SEEK_DATA scan, ul_parse_size suffixes, -v human output (util-linux fallocate port)

**Status:** Beta · stability `beta` · rust · GPL-3.0-or-later

## Component Contract

- **Provides:** `fallocate`, `sigmaos-fallocate`, `file-prealloc`
- **Depends on:** none declared
- **Test evidence:** `29 tests green; differential vs util-linux 2.41.3 fallocate byte-identical stdout/stderr/rc across 90+ invocations incl. file-state comparison`
- **Next milestone:** none — flag-complete port

## Overview

`fallocate` preallocates or deallocates space in files — a faithful
port of util-linux `fallocate(1)` (2.41 semantics).

## Usage

```sh
sigmaos-fallocate -l 1G disk.img       # allocate 1 GiB
sigmaos-fallocate -p -o 4K -l 1M f     # punch a 1 MiB hole
sigmaos-fallocate -d bigfile           # convert zero runs to holes
sigmaos-fallocate -v -l 8K newfile     # verbose allocation
```

## Options

| Option | Meaning |
|---|---|
| `-c`/`--collapse-range` | remove a range (needs fs support) |
| `-d`/`--dig-holes` | detect zeroes → holes (whole file by default) |
| `-i`/`--insert-range` | insert a hole, shifting data |
| `-l`/`--length <num>` | range length (required except `-d`) |
| `-n`/`--keep-size` | maintain apparent file size |
| `-o`/`--offset <num>` | range offset (default 0) |
| `-p`/`--punch-hole` | replace range with a hole (implies `-n`) |
| `-z`/`--zero-range` | zero and ensure allocation |
| `-x`/`--posix` | use `posix_fallocate(3)` |
| `-v`/`--verbose` | report the operation |
| `-h`, `-V` | help / version |

## Behaviour notes

- `<num>` uses util-linux `ul_parse_size`: `strtoumax` base-0
  (`010`→8, `0x10`→16), `K`–`Y` 1024-suffixes (lowercase ok),
  `KB`-style 1000-suffixes, `KiB`-style explicit-1024, decimal
  fractions (`1.5M`), overflow → invalid.
- Missing file is **created** only for the default allocation mode
  (`O_CREAT`); range modes and `-d` require an existing file.
- Mode flags are mutually exclusive per the reference's two-group
  matrix (`-n` conflicts with `-c`/`-i`/`-x`, not with `-p`/`-d`/`-z`).
- `-d` scans data extents via `SEEK_DATA`/`SEEK_HOLE` and punches
  all-zero runs with `PUNCH_HOLE|KEEP_SIZE`, including the
  block-boundary over-allocation quirk.
- Verbose output uses the reference's human-size formatter
  (`8 KiB (8192 bytes) allocated.` / `hole created.` /
  `converted to sparse holes.`).

## Build & test

```sh
cargo build && cargo test
cargo clippy --all-targets -- -D warnings && cargo fmt --check
```

License: GPL-3.0-or-later.

## See Also

- [Repository](https://github.com/AaryanSinghChauhan09/SigmaOS-fallocate)
- [README](../README.md) · [AGENTS](../AGENTS.md) · [COMPONENT.toml](../COMPONENT.toml)
- [SigmaOS Fleet Registry](https://github.com/AaryanSinghChauhan09/SigmaOS)
- [SigmaOS Documentation](https://github.com/AaryanSinghChauhan09/SigmaOS/wiki)
