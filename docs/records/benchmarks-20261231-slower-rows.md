# Rows slower than their own best in the December 31 nightly

The nightly of 2026-12-31 measured `235e1d8bce13` and is compared with the night before, `0c3d7ff78dce`, and with older bests (#1968). No row named there lost to the compiler or the runtime's own work. Three rows depend on where the linker puts one hot function, which is a loss a build flag can remove.

"Old" is the night before (`0c3d7ff78dce`), or the row's own best where one is named. "New" is `235e1d8bce13`. Counts are net instructions per operation. The paired ratio is new over old time, medians of interleaved processes in one locked sitting. The layout ratio is the geometric mean over 12 seeded function orders a side, with its 99% bootstrap interval.

| Row | Backend | Nightly | Count, old | Count, new | Paired | Over 12 layouts | Finding |
| --- | --- | ---: | ---: | ---: | ---: | --- | --- |
| array-from | C | 1.11 | 6,929,936 | 6,929,952 | 1.004 | | Noise: same emitted C |
| array-from | LLVM | 1.15 | 6,925,947 | 6,925,948 | 1.006 | | Noise: same IR |
| array-from | JVM | 1.56 | 3.78M | 3.66M, 4.08M | 1.069 | | Noise: same class file |
| immutable-update | JVM | 1.46 | 638k, 754k | 725k–847k | | | Noise: same class file |
| jetstream-gaussian-blur | JVM | 1.30 | 714M (3 of 5), 895M, 1,088M | 693M–717M (3 of 6), 1,084M (3 of 6) | 1.06 | | Noise: only an uncalled error-text method differs |
| json-quote | LLVM | 1.18 | 45,935 | 45,935 | 1.003 | | Noise: same IR |
| json-quote | JVM | 1.23 | 103k–105k | 98k–104k | 1.035 | | Code changed (`d2d282ba51`, `17b90c38cf`); no loss shown |
| node-utf8 | LLVM | 1.19 | 994,957 | 994,954 | 1.140 | 1.022 (0.954–1.091) | Placement of `utf8Decode`, moved between `ecbbb8be26c3` and `6ebc16a95a78` |
| str-to-number | C | 1.10 | 92,074 | 88,746 | 1.038 | 0.997 (0.967–1.029) | Code changed (`6ebc16a95a`), 3.6% fewer instructions; no loss |
| str-to-number | LLVM | 1.12 | 92,074 | 88,746 | 1.023 | 0.994 (0.971–1.016) | As on C |
| printer-erased | C | 1.27 | 233,113 at `a5eedef86188` | 233,112 | 1.242 | 1.047 (0.965–1.139) | Placement of `work`, moved between `4ed6bad36d45` and `3a50930334e3` |
| str-join | LLVM | 1.12–1.15 | 13,577 at `37495cb4c4c8` and `2a2f3eb5fb9d` | 13,577 | 1.111 against `2a2f3eb5fb9d` | 1.004 (0.965–1.043) | Placement of `nts_array_join_str_bounded`, moved in the same range as `printer-erased` |
| growth-grown | C | 1.07 | 684,649 at `a5eedef86188` | 684,645 | 1.008 | | Noise |

`2a2f3eb5fb9d` stands for the `str-join` best at `256fac685309`, which has no pin; it is seven hours older. The instruction counts at `37495cb4c4c8` agree.

## array-from

The emitted C, the LLVM IR and the class file are byte-identical at the two commits. In the linked C and LLVM programs six functions differ (`nts_destroy` and five of the cycle collector's), and only by the offset of environment fields: the rejected-promise list gained one field in front of them. The nightly's own C++ reference moved with the row, 543.9 to 604.5 µs (1.11). Today both commits run at 297 to 299 µs, so the night of `0c3d7ff78dce` was the unusual one.

On the JVM the loaded runtime classes differ in a named constant and in the text of a typed array, neither of which the row reaches. The class file has not changed since `37495cb4c4c8` (12-25), and over the seven nights since then the row varied from 0.90 to 1.39 ms.

## Rows that depend on placement

The function bodies are the same and the counts are equal, and yet each build repeats its time. Over 24 seeded links (12 orders, two commits) the start of one function within a 64-byte line separates the fast from the slow links with no overlap.

| Row | Function | Starts at 32–63 | Starts at 0–31 | Every loop on 64 bytes, 12 links |
| --- | --- | ---: | ---: | ---: |
| printer-erased C | `work` | 8.05–8.37 µs | 9.93–10.64 µs | 7.97–8.28 µs |
| node-utf8 LLVM | `utf8Decode` | 34.3–35.7 µs | 38.8–40.5 µs | 35.7–36.8 µs |
| str-join LLVM | `nts_array_join_str_bounded` | 0.606–0.619 µs | 0.650–0.685 µs | 0.530–0.557 µs |

Aligning every function to 64 bytes and leaving loops at 32 made the first two rows steady at their slow time (10.23–10.57 and 40.0–41.1 µs). So the alignment of the loops inside decides it. Loops at 64 bytes grew the text of these three programs by about 6%.

The commits that moved the functions changed other code: `903f6ef48a` is the one that touched the two runtime functions which grew in `printer-erased` and `str-join`, and `68d2221777` and `6ebc16a95a` are the two runtime changes in the `node-utf8` range. None of them made these rows do more work.

## JVM rows

The JVM's time and count vary between processes of one class file. `gaussian-blur` settles at about 0.71 or 1.08 billion instructions an operation at either commit. `json-quote` is the one row whose workload code changed: `unicodeEscape` builds its text in one sized builder. Eight processes a side took 5.95–7.21 and 6.17–7.56 µs. The control, `array-from` with identical classes in the same sitting, moved by more (1.069).

## Method and limits

The older side was emitted by its pin and linked with the `235e1d8bce13` benchmark driver under the harness's flags. At `235e1d8bce13` that recipe gives `array-from` C the functions of the harness's own executable. Counts come from `tooling/bench/count-driver.ts`. Timings ran on CPU 4 through `with-lock.sh`. The seeded links use lld, because the order file is its option; the paired column uses the harness's default linker. The 64-byte measurement covers three rows only and says nothing of the others.

Scripts and logs: `~/.cache/nts-scratch/keep/1968-slower-rows.tar.zst`, SHA-256 `d2aad04131fb86c18dbc198b58daf2ddad0eaf1845aa293d640fd593e72f904b`.
