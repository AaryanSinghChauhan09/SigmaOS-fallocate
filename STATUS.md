# STATUS — SigmaOS-SigmaOS-fallocate

## Maturity

Beta — implemented, tested, oracle-verified.

## What works

- `fallocate(2)` and `posix_fallocate(3)` paths with all mode flags:
  KEEP_SIZE, PUNCH_HOLE, COLLAPSE_RANGE, ZERO_RANGE, INSERT_RANGE.
- Full `ul_parse_size` port: base-0 numbers (octal/hex), 1024/1000/
  explicit-iB suffixes, decimal fractions with the reference's
  digit-wise frac accumulation, ERANGE → invalid.
- `-d/--dig-holes`: SEEK_DATA/SEEK_HOLE extent scan, `st_blksize`
  buffered reads, all-zero detection, punch-hole runs incl. the
  trailing `+st_blksize` block-boundary quirk and the un-reset
  `hole_sz` carry-over across extents.
- util-linux-faithful diagnostics: getopt errors get
  `Try 'fallocate --help'`; semantic errors do not; two-group
  `ul_excl_t` mutual-exclusion matrix with long-name listing;
  long-option unique-prefix abbreviation (`--col`, `--dig`).
- `size_to_human_string` port incl. the no-promotion quirk
  (`1048575` → `1024 KiB`).

## Verification

- 12 lib + 17 CLI tests green; clippy `-D warnings` + fmt clean.
- **90+ invocation differential vs util-linux 2.41.3 fallocate**:
  stdout/stderr/rc byte-identical, plus resulting file size/blocks
  and `cmp` content equality for mutating operations.

## Known limits

- `posix_fadvise` cache hints from the reference's dig-holes loop
  are omitted (no observable output difference).
- Filesystem-dependent failures (ENOSPC, EOPNOTSUPP, EFBIG)
  surface the kernel errno exactly like the reference.
