# Loop alignment: 32 or 64 bytes

**Loops stay on 32-byte boundaries.** At 64 bytes three rows stop depending on where the linker puts them, and all native rows together gain 0.5%. Against that, `dispatch` runs at the slower of its two speeds in every link, code grows by 5.7%, and 166 columns count more instructions. The coordinator judged that no clear win (#1978).

Measured on 2026-12-31 with the compiler at `e25dcd340e` (its emission is `d0e840d46a82`'s) and clang 23.1.7 on an i9-14900K. Each native row was built once and its kept ThinLTO objects were relinked at each alignment, so only the link's code generation differs. 310 C and LLVM columns ran; 16 more linked and abort on main for reasons of their own.

## The choices

Counts are net user instructions at equal work. Times are the best of two processes a side, one link each, in locked sessions. Everything is relative to loops at 32.

| Loops at | Count, geomean | Count, worst | Text | Stripped | Time, geomean | Columns >3% faster / slower |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 64, every loop | 1.0031 | 1.068 | 1.057 | 1.028 | 0.995 | 45 / 26 |
| 64, innermost only (others 32) | 1.0027 | 1.068 | 1.047 | 1.023 | not screened | |
| 64, padding at most 32 | 0.9979 | 1.023 | 0.985 | 0.993 | 0.999 | 45 / 36 |

The 29 columns whose count rises by more than 1% take 0.998 of their time at 32, and the other 281 take 0.995. In all 326 programs, no function differs between 32 and 64 by anything but no-ops. The link's own instructions are 0.989 to 1.000 of what they were in six programs. As `nts build` ships them, `size-hello` goes from 114,168 to 118,264 stripped bytes and `size-json` from 306,704 to 318,992, the same on both backends.

## The three rows that depended on placement

Median and range in µs of eight processes: four link orders, two rounds.

| Row | 32 | 64 | 64, innermost | 64, bounded |
| --- | ---: | ---: | ---: | ---: |
| printer-erased C | 9.34 (8.21-12.93) | 8.27 (8.18-8.55) | 8.27 (8.17-8.87) | 8.37 (8.23-8.45) |
| node-utf8 LLVM | 37.8 (35.0-41.1) | 36.8 (36.3-37.1) | 40.4 (39.7-41.0) | 37.0 (36.7-38.0) |
| str-join LLVM | 0.639 (0.614-0.763) | 0.561 (0.541-0.761) | 0.562 (0.551-0.767) | 0.621 (0.611-0.640) |

Under twelve link orders the hot function of each starts at 0 or 32 in its line at 32, and always at 0 with each of the other three. So a fixed place is not enough: innermost-only fixes `node-utf8` at its slow one. In the screening, bounded padding read 1.18 on `str-join` LLVM and 1.79 on `json-stringify-fused` C.

## The rows that read slower on one link

The 31 columns more than 2.5% slower at 64 were relinked under eight seeded orders a side. The fastest 64-byte link is inside the 32-byte range in all of them. The ones whose mean moved by more than 2.5%, in µs:

| Column | 32, range | 64, range | Mean ratio |
| --- | ---: | ---: | ---: |
| dispatch C | 10.88-24.75 | 19.88-24.64 | 1.442 |
| dispatch LLVM | 10.86-23.97 | 22.61-24.43 | 1.367 |
| str-append-field C | 13.27-14.60 | 14.20-14.96 | 1.056 |
| node-utf8 C | 35.94-39.62 | 38.11-39.23 | 1.033 |
| json-scan C | 1.333-1.449 | 1.414-1.463 | 1.031 |
| array-methods C | 2.488-2.548 | 2.507-2.747 | 1.029 |
| str-to-number C | 3.231-3.455 | 3.405-3.489 | 1.028 |
| json-build-append LLVM | 7.747-8.096 | 7.510-7.875 | 0.973 |
| promise-all-over-set C | 0.294-0.343 | 0.293-0.306 | 0.974 |
| str-trim C | 1.036-1.220 | 1.060-1.085 | 0.963 |
| json-stringify-doc C | 1583-2212 | 1491-2156 | 0.949 |
| upcast C | 5.565-6.380 | 5.558-5.667 | 0.926 |
| clbg-binary-trees C | 3318-3950 | 3220-3389 | 0.922 |
| parse-float C | 1.580-1.800 | 1.527-1.562 | 0.916 |

## Why placement decides these rows

The hot function's code, paddings frozen, was started at each multiple of 4 in a 64-byte line, with nothing else changed. Best of two processes, µs:

| Function's start | 0 | 4 | 8 | 12 | 16 | 20 | 24 | 28 | 32 | 36 | 40 | 44 | 48 | 52 | 56 | 60 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| dispatch C | 22.8 | 10.6 | 10.6 | 10.5 | 10.6 | 10.6 | 10.7 | 10.5 | 10.6 | 24.9 | 20.7 | 10.6 | 10.7 | 10.7 | 10.6 | 21.3 |
| dispatch LLVM | 10.8 | 23.1 | 23.4 | 25.0 | 10.9 | 10.9 | 10.9 | 29.7 | 23.5 | 23.8 | 22.7 | 10.5 | 10.6 | 10.6 | 10.7 | 10.6 |
| printer-erased C | 9.61 | 9.39 | 8.25 | 8.89 | 8.98 | 8.76 | 8.92 | 8.78 | 7.88 | 7.87 | 7.97 | 8.25 | 8.16 | 8.24 | 8.36 | 8.48 |
| node-utf8 LLVM | 39.4 | 40.2 | 37.7 | 37.6 | 39.7 | 37.7 | 38.1 | 37.3 | 34.9 | 35.2 | 35.5 | 37.4 | 39.3 | 39.6 | 35.8 | 37.2 |
| str-join LLVM | 0.655 | 0.646 | 0.663 | 0.623 | 0.671 | 0.693 | 0.671 | 0.671 | 0.596 | 0.609 | 0.529 | 0.536 | 0.581 | 0.546 | 0.665 | 0.719 |

At 32-byte alignment the linker can only pick the columns 0 and 32. `str-join` also varies between processes of one binary, by up to 1.7 from offset 28 on.

Counters on CPU 4, per 1,000 instructions, at a slow and a fast start. Instructions, taken branches and mispredictions agree within each pair.

| Row, starts | Cycles | From the loop buffer | From the decoder | Empty front-end slots |
| --- | ---: | ---: | ---: | ---: |
| dispatch C, 0 and 4 | 396 / 180 | 71 / 784 | 70 / 0.5 | 1531 / 205 |
| printer-erased C, 0 and 36 | 205 / 168 | 0 / 0 | 0.4 / 0.3 | 270 / 35 |
| node-utf8 LLVM, 4 and 36 | 203 / 176 | 186 / 131 | 0.7 / 1.3 | 253 / 111 |
| str-join LLVM, 20 and 40 | 267 / 204 | 7 / 3 | 1.3 / 0.4 | 617 / 307 |

- **`dispatch`: the loop buffer.** At a fast start 92% of the micro-ops are replayed by the CPU's loop buffer (LSD), at a slow one 8%. There the loop does not lock into it, because part of it is never in the decoded-instruction cache: the precise misses fall in one 64-byte line of case bodies, 5,000 to 30,000 samples against 23. Counting the entries such a line needs explains most offsets but not all, so the exact limit is not established. The code is clang's: nts emits a plain `switch`, which clang unrolls by two into `op; jmp` cases.
- **The other three: fetch bandwidth.** They hardly miss the decoded cache. A slow start leaves two to eight times the empty slots, which fits short hot blocks split across lines. In `str-join` those blocks are the runtime's own, a separator whose size is asked again at every element.

## Limits

The columns that read within 2.5% on one link were not relinked. The 32-byte side of the screening is one draw a column. The seeded links use lld, because the order file is its option; the counts and the screening use the default linker. The offset sweep moves whole functions, so it says nothing of their loops against each other. No JVM, WebAssembly or ARM64 program is affected.

Scripts, counts and timings: `~/.cache/nts-scratch/keep/1978-loop-alignment.tar.zst`, SHA-256 `ecc4eda62a84492d75a0f54f577f47efc6ea1229927897a38d1046943b8a42ce`.
