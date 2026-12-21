# December 21 own-best instruction counts

The December 21 nightly at `1f0ef07b26fb` flagged six cells across five workloads. The nightly counts are within band or lower for five cells. The above-band own-best comparison for `str-append-length` C matches the accepted full-check baseline for the same driver. The size of the timed gaps remains unexplained by instructions. Load and linked layout remain candidates. [Measurement task](https://github.com/AkisArou/nts/issues/1741) · [Archived nightly](../../results/benchmarks/runs/2026-12-21-1f0ef07b26fb-1afd1f0c26704a2798e374c89891f24f.json) · [Load evidence](https://github.com/AkisArou/nts/issues/1628#issuecomment-7916297654)

## Count verdicts

The native values are medians of two matched-repetition runs. Each JVM value is the median of three matched runs with a warmup of at least 16× both arms’ original calibration. The published bands are 0.01% for native columns and 9.68% for the JVM cohort. The repeat ranges and checksums are retained with each bracket.

| Cell | Own-best revision | Nightly time / best | Best instructions/op | Nightly instructions/op | Count change | Work and warmup in each arm | Verdict |
| --- | --- | ---: | ---: | ---: | ---: | ---: | --- |
| `str-append-length` C | `ab4736a5985a` | 1.318× | 311,941.5576 | 312,044.5483 | +0.03302% | 321 | Matches accepted same-driver baseline of 312,044.5265 instructions/op |
| `str-append-length` JVM | `e9f11566bf88` | 1.159× | 489,882.2578 | 496,247.9189 | +1.29943% | 3,440 | Within JVM cohort band |
| `str-append-loop` C | `ab4736a5985a` | 1.134× | 326,100.5791 | 318,510.5854 | −2.32750% | 316 | Count decreased |
| `printer-erased` C | `e9f11566bf88` | 1.124× | 235,160.0516 | 235,160.0587 | +0.000003% | 426 | Within native band |
| `number-format` LLVM | `5c9b6ac5174c` | 1.247× | 18,284.0019 | 18,284.0057 | +0.000020% | 5,470 | Within native band |
| `generic-classes` JVM | `5c9b6ac5174c` | 1.261× | 64,172.6932 | 64,227.0757 | +0.08474% | 25,008 | Within JVM cohort band |

The nightly’s initial one-, five- and fifteen-minute loads were 23.59/28.73/31.57. The `generic-classes` row’s one-minute load was 26.82 → 26.44, compared with 4.28 → 3.85 at its own best. For `number-format` it was 14.31 → 14.50, compared with 2.02 → 1.98. Earlier locked profiling of `str-append-loop` C demonstrated a layout-mediated wall-time gap with fewer instructions at its verified pin. The December 21 count for that row also fell. [Prior profile](str-append-loop-c-1217.md) · [Layout investigation](https://github.com/AkisArou/nts/issues/1724)

## Adjacent first-parent count crossing

The first-parent search used 321 work and warmup operations at each probe. The adjacent pair `8fd8883b45d5` → `be6e1742e580` crossed the own-best limit of 311,972.75 instructions/op, from 311,282.2087 to 312,041.6355. The C emitter replaced the comparison with the refused-string sentinel after `nts_str_append` with a comparison of the returned length to `NTS_STRING_LIMIT`. The nightly emits the same length test. The parent and change agreed with Node on checksum `40e6f80000000000`. The earliest crossing remains unresolved. Earlier unmeasured revisions include `95521ee8d7`, which changes the same overlength-string refusal path between two below-band probes. [Measured change](https://github.com/AkisArou/nts/commit/be6e1742e5802ed6bfd3226c5f2328580125484b) · [Earlier refusal change](https://github.com/AkisArou/nts/commit/95521ee8d707832e966d51be8f27b89203456d11)

The accepted full-check C snapshot at `2d3bd51c926b` carries 100,166,293 instructions over 321 operations, or 312,044.5265 instructions/op, recorded fresh at `e8801df24ea6` under driver `41096bf0fc80`. The nightly measured 312,044.5483 on that same driver. A probe before dispatch colouring and keyed hashing had already measured 312,044.54. [Full-check recording revision](https://github.com/AkisArou/nts/commit/e8801df24ea6e8fa05495e1c82329ce306735fd4)

Commit `9fa4b9eda431` records #1478’s historical approval of 312,046 instructions/op under driver `73773f455c72`. Commit `a69f86be4f` retired the row when the driver changed. The measured crossing is part of #1478’s existing string-limit work. The nightly matches the accepted same-driver baseline, so #1478’s existing decision resolves the count follow-up. [Historical approval](https://github.com/AkisArou/nts/commit/9fa4b9eda431e93fe5f15c11895d6d6d706af1) · [Approval retirement](https://github.com/AkisArou/nts/commit/a69f86be4ffddcc4f50463f73fdf3214e921340b)

## Provenance

Each revision used its own release `nts-bench`. The historical build script temporarily detached the pool checkout. Its embedded source digest was checked against the revision and the binary’s SHA-256 was retained. The runner selected CPU 16 with clang 23.1.5 and perf 7.3.4-1. Every arm used the `count-driver.ts` blob `a73e0b806776635c029cade56fcd9d89db436284` from accepted main `2d3bd51c926b`. The current harness identity was `41096bf0fc80e909c4146681c54821bf4ff2305617e7c45b8339c47e05bd910e`. All three older endpoint harnesses carried `f39b5de088e9481be5df9927bacc740089acfb3f79db05abb9dc88038b3f0b8f` with that same driver substituted. The cases and common drivers had identical tracked source across these endpoints.

Paths are relative to `~/.cache/nts-scratch/1741/counts/`.

| Path | SHA-256 |
| --- | --- |
| `endpoint-calibrated.tsv` | `20d53b24f540993a6b5911be1df4320031d8839b664a117b8ecc55ea1a9f2306` |
| `endpoint-replays.jsonl` | `d372d5a4417cb4bfd260a7faffbd1beebbcb310710527745dd996c84812c8f6a` |
| `nightly-conditions.json` | `5b084789e78d287ddff37864744ad11dfb3e5dc4dab9c3c4d94e2beb115f23d6` |
| `best-conditions.json` | `386e38d9cccf2b07a79a2b07f3d1d297384b1cfe401cf653e8b32216f3df8246` |
| `bisection-str-append-length.tsv` | `5bea554fdd4e19b694f6fdf410282b00949692154eb6d70c00d2c6e561d58d3a` |
| `accepted-str-append-length-c.txt` | `f556e0ead3a607a4b7cc84bb60ab9bd4c8893673ebaf6cd9779d90e6fd228f3e` |
| `SHA256SUMS` | `66d9663a68554a2edd6e19b52eda84165520d36e33331dafba681cbc1c80d5a5` |
