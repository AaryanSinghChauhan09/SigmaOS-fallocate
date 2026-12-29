# SigmaOS-fallocate

Preallocate or deallocate file space: fallocate(2)/posix_fallocate modes, punch/zero/insert/collapse ranges, dig-holes SEEK_DATA scan, ul_parse_size suffixes, -v human output (util-linux fallocate port)

## Overview

`SigmaOS-fallocate` — Preallocate or deallocate file space: fallocate(2)/posix_fallocate modes, punch/zero/insert/collapse ranges, dig-holes SEEK_DATA scan, ul_parse_size suffixes, -v human output (util-linux fallocate port). It follows the fleet-wide
engineering principles: single responsibility, fail-fast errors, secure
defaults, AAA-tested code, and SigmaOS identity only.

## Component Contract

See `COMPONENT.toml` for the machine-readable contract (`provides`,
`depends_on`, maturity). See `AGENTS.md` for agent/contributor rules.

## See Also

- [SigmaOS](https://github.com/AaryanSinghChauhan09/SigmaOS) — fleet connector and registry
