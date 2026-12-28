# face-fields: the 12-27 time is the row's ordinary one, and its own-best cells were unusually fast

The 12-27 nightly at `256fac685309` compared `face-fields` with its own best, the 12-26 nightly at `ab914b89e745`:

- **nts C** was slower than best across comparators, with backend time 1.108× against an allowance of 1.05×.
- **nts LLVM** had backend time 1.086×. It was slower than best against Bun JIT, Bun AOT and ScriptC. Against node its ratio change was 1.071× within a 1.076× allowance, so it was not flagged across comparators.

The 38 commits between those nights left nts's output for `face-fields` byte-identical. A replay of the nightly's link under clang 23.1.5 and 23.1.7 gives identical `.text`. Under glibc r95, the counted instructions are equal under both clangs. The slowdown was therefore not reproduced as a clang effect. These measurements do not establish instruction equivalence across the two nightlies' runtime environments. The binary calls dynamically linked libc code outside the compared `.text`, such as `malloc` through `nts_alloc`, and the glibc r78 environment was measured only for elapsed time. The 12-27 time is the row's median. The 12-26 own-best C and LLVM cells were 8–10% faster than their medians, in a stretch of the night when neighbouring rows were fast in every column. The cause of that speedup is not identified. Locked sittings measure the ordinary time again.

How nightly timings and own-bests are qualified by machine conditions is [#1628](https://github.com/AkisArou/nts/issues/1628), which carries this evidence ([comment](https://github.com/AkisArou/nts/issues/1628#issuecomment-8147025788), [correction](https://github.com/AkisArou/nts/issues/1628#issuecomment-8148036053), [qualification](https://github.com/AkisArou/nts/issues/1628#issuecomment-8152998825)). No nts task follows from this row. [Measurement task](https://github.com/AkisArou/nts/issues/1831)

## The program is the same at both pins

The four outputs below were made with each pin's full-check compiler (`~/.cache/nts-pins/<sha>/nts`) on `benchmarks/cases/face-fields`, with `--rc` and the corpus `tsconfig.fixtures.json`. Each is byte-identical at both pins. The 12-27 nightly compiled `face-fields.specialized.c` and `face-fields.specialized.ll`, and those files are the same bytes as the `emit-c` and `emit-llvm` outputs. Between the pins, `runtime/`, `benchmarks/common` and `tooling/bench/src` have no diff. So a bisection over nts commits on a fixed host has identical compiler output at its endpoints, and has nothing to find. Equal counts are claimed below only for the measured glibc r95 arms.

| Output | SHA-256 at both pins |
| --- | --- |
| `nts emit-c --rc` (= nightly `specialized.c`) | `00cc6c5908408183fead1e3a04a471d5bbcdfaf93095f89d46ccef7abfaf0faf` |
| `nts emit-llvm --rc` (= nightly `specialized.ll`) | `2e20368d6dd62b0dff6fceaad8912ecfd1fffd0fd63af1875233089e89ad9dcd` |
| `nts hir --prepared --backend c --rc` | `fe44728b994b658e14624b5424ee312ee9aa0e2ad6d62a61c78814f23d6deadb` |
| `nts hir --prepared --backend llvm --rc` | `1fd1c3172645f69329dccfc8bbca73b6b2e774a2f2dc3612f47e2235a4077935` |

## Counts are the same under both clangs

On 2026-12-27 at 17:38 +0200 the host updated several packages:

| Package | From | To |
| --- | --- | --- |
| clang, llvm, llvm-libs, lld | 23.1.5-1 | 23.1.7-4 |
| glibc | 2.44+r78 | 2.44+r95 |
| perf | 7.3.4 | 7.4 |

The 12-26 run records `clang version 23.1.5` and the 12-27 run `23.1.7`; the 12-27 nightly started at 18:11Z. The nts C and LLVM columns pass through host clang (`-O2 -flto=thin -march=x86-64-v3 -falign-loops=32` and a ThinLTO link), and nts JVM, node and Bun do not.

The 23.1.5-1 packages were unpacked from the pacman cache into scratch. Wrappers for `clang` and `clang++` set `LD_LIBRARY_PATH` only for themselves, never for nts or nts-bench. With those wrappers first on `PATH`, a release `nts-bench` built at `256fac685309` counted `face-fields` and `upcast` three times under each clang. Each repeat ran the two clangs at once on CPUs 16–23 and 24–31, with `NTS_BENCH_LANES=c,llvm`, so node only checks the answers. Each arm's bitcode objects and linked binary carry `clang version 23.1.5` or `23.1.7` in their `.comment` and identification strings. These are net user-mode instructions per operation, with the host glibc, r95, in every arm:

| Row | Clang | Repeats | nts C | nts LLVM |
| --- | --- | ---: | ---: | ---: |
| `face-fields` | 23.1.5 | 3 | 98,586 | 98,587 |
| `face-fields` | 23.1.7 | 3 | 98,586 | 98,587 |
| `upcast` | 23.1.5 | 3 | 113,713 | 113,708 |
| `upcast` | 23.1.7 | 3 | 113,713 | 113,708 |

All six repeats of each row agree to the instruction per operation. At main `b0f4b864bd12`, one count under host clang gave the same `face-fields` and `upcast` values. The full check's accepted snapshot under the current count driver (`13502f65ff46`) holds 101,050,662 instructions over 1,025 operations on C (98,586.0) and 100,065,579 over 1,015 on LLVM (98,586.8). No count was taken under glibc r78.

## The linked code is the same under both clangs

The 12-27 nightly's own build receipts, from `face-fields.row.json`, were replayed by hand under each clang. The verbose link under 23.1.5 names the gold plugin from the unpacked tree, `clang-23.1.5/usr/bin/../lib/LLVMgold.so`. For `face-fields`, the whole `.text` of the C and LLVM binaries is identical at the same addresses. The only difference is the ThinLTO `.llvm.<hash>` suffixes on local symbols. `work` is 238 instructions on C and 249 on LLVM, counting only instruction lines (`awk '/^\t/' manual/dis-nts-23.1.7-work.s | wc -l`, and the same for `manual/dis-ntsllvm-23.1.7-work.s`), with two `nts_alloc` calls and one `nts_release_counted` call. The nightly binary's `.text` differs from the 23.1.7 replay only in `.rodata` string offsets, from include paths of different lengths.

The same replay was attempted for each nts C row of that nightly, with the shared runtime and `main.cpp`. The script tries 23.1.5 first and stops a row at its first failure, so a failed row was never built under 23.1.7.

| Rows | Outcome |
| ---: | --- |
| 121 | built under both; `.text` identical |
| 0 | built under both; `.text` differs |
| 41 | failed under 23.1.5 at link: missing only `work`, which the driver calls and the row does not export |
| 14 | failed under 23.1.5 at link: missing only runtime or host symbols the shared replay does not link (`nts_str_to_lower_case_changed` and `nts_str_to_upper_case_changed` 6, the four `nts_str_normalize_*` 4, `nts_str_to_upper_case_changed` alone 1, `nts_str_to_upper_case` 1 (`clbg-k-nucleotide`), `nts_bench_drain`, `nts_bench_host_start` and `nts_bench_settle` 1 (`event-loop-promises`), the `nts_json_*` tape symbols 1) |
| 3 | failed under 23.1.5 at link: missing `work` and other symbols: `work` with `nts_bench_drain`, `nts_bench_host_start` and `nts_bench_settle` (`event-loop-files`, `event-loop-timers`), and `work` with `nts_str_to_upper_case` (`jetstream-validatorjs`) |
| 3 | failed under 23.1.5 at compile time: a missing driver for `elementwise` and `event-state`, and an incompatible-pointer error in `octane-navier-stokes` |
| 3 | stopped unfinished: `jetstream-ai-astar`, `jetstream-flight-planner`, `jetstream-stanford-crypto-aes` |

For `face-fields` and the 121 rows that built under both clangs, the clang update did not change the linked `.text`. The other 64 rows were not compared. The categories are disjoint, and the 61 failures are classified from each row's 23.1.5 error log (`sweep-categories.txt`).

## Interleaved timing of identical code

An ad hoc script ran under `with-lock.sh --key perf-1831-face-fields` on CPU 4. It made seven rounds, each in the same fixed order. Each round ran the replayed binaries under both clangs, each with glibc r95 and with r78 through r78's own loader, and the 12-27 nightly binary. The log keeps one ns/op line per run, with no per-run sibling or load observation. Every run agreed on checksum `410573a800000000`.

| Column | Toolchain | glibc | Median ns/op | Min | Max |
| --- | --- | --- | ---: | ---: | ---: |
| nts C | clang 23.1.5 | r78 | 3596.6 | 3591.6 | 3609.7 |
| nts C | clang 23.1.5 | r95 | 3594.3 | 3586.1 | 3621.7 |
| nts C | clang 23.1.7 | r78 | 3609.0 | 3589.0 | 6370.4 |
| nts C | clang 23.1.7 | r95 | 3605.6 | 3587.3 | 6714.2 |
| nts C | 12-27 nightly binary | r95 | 3592.3 | 3591.1 | 3630.9 |
| nts LLVM | clang 23.1.5 | r78 | 3591.8 | 3587.7 | 5479.8 |
| nts LLVM | clang 23.1.5 | r95 | 3587.1 | 3584.7 | 3605.0 |
| nts LLVM | clang 23.1.7 | r78 | 3589.9 | 3586.8 | 6572.3 |
| nts LLVM | clang 23.1.7 | r95 | 3590.7 | 3588.8 | 3762.7 |
| nts LLVM | 12-27 nightly binary | r95 | 3587.1 | 3583.6 | 3632.7 |

The arm medians span 0.6%. Six of the 70 runs were 5479–6714 ns, so the spread is wide:

- round 2: three runs, at positions 3, 4 and 9 of the round's ten: the two 23.1.7 C arms, then the 23.1.7 LLVM r78 arm after four runs near 3600 ns
- round 3: one run, the 23.1.5 LLVM r78 arm
- round 7: two runs, the 23.1.7 C arms

The other arms of rounds 2 and 7 stayed near 3600 ns, including both 23.1.5 C arms and the nightly controls. With a fixed order and no per-run conditions, the log cannot attribute those outliers. It adds timing evidence beside the counts and the `.text` comparison, and does not replace them. It is the only measurement under glibc r78.

## The own-best cells

In the table below, each cell is divided by that row's median over the 14 nightlies from 12-06 to 12-27, as stored on main. Columns are in the order the benchmark measures a row's native columns (C, f64, C++, LLVM, then JVM and the host columns). Load is the one-minute load before the row. A run record gives each row's start and end time, but not the time of each cell or attempt.

| Night, row start | Row | nts C | nts f64 | C++ | nts LLVM | nts JVM | node | Load |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 12-26 09:35:09Z | `event-state` | 0.904 | 0.958 | 0.946 | 0.923 | 0.911 | 0.936 | 43.9 |
| 12-26 09:35:41Z | `exceptions` | 0.921 | 0.913 | 0.909 | 0.917 | 0.916 | 0.918 | 29.6 |
| 12-26 09:36:31Z | `face-fields` (own best) | 0.910 | 0.970 | 0.967 | 0.920 | 1.003 | 0.990 | 15.4 |
| 12-26 09:37:21Z | `fib` | 1.000 | 0.996 | 0.973 | 1.007 | 1.003 | 0.997 | 15.6 |
| 12-27 19:25:19Z | `face-fields` (flagged) | 1.009 | 1.005 | 0.993 | 0.999 | 0.992 | 1.004 | 27.8 |
| 12-18 17:05:29Z | `face-fields` | 0.924 | 0.907 | 0.922 | 0.912 | 0.925 | 0.917 | 7.8 |

On 12-26 the two rows before `face-fields` were 8–10% fast in nearly every column. `face-fields` had fast C and LLVM cells (0.910, 0.920), while the f64 and C++ cells measured between them were only 3% fast (0.970, 0.967), and JVM and node were at their medians. The fast cells therefore cluster in a stretch of the night, but no single window that closes during `face-fields` explains their order. The cause is not identified. A run record keeps load, memory and sibling ticks per row, but no clock frequency and no per-attempt time, and the loads in that stretch run from 15 to 44. The 12-18 night shows every column of the row fast at load 7.8. Across the other eleven nights `face-fields` nts C ran 3572–3676 ns, against the own-best of 3309 ns.

On 2026-12-28 between about 10:05Z and 10:25Z, `kswapd0` and `kcompactd0` were seen on CPUs 5 and 4, and `with-lock.sh` refused to start several times because CPUs 4–5 were not quiet. A later probe of effective clock was refused for the same reason.

## Locked sittings

Three agent sittings ran under `with-lock.sh --wait --key bench-session target/release/nts-bench --sitting … face-fields upcast`. Each one compares against the stored nightly records. Backend time is the current time divided by the own-best's, and its allowance is 1.05× or the two spreads' product.

| Sitting | Clang | Load start→end | `face-fields` C / LLVM ns | Spread C / LLVM | Backend time C / LLVM | `face-fields` verdict |
| --- | --- | --- | --- | --- | --- | --- |
| `256fac685309` | 23.1.5 | 36.5 → 38.4 | 3657.9 / 3662.4 | 1.019 / 1.532 | 1.105× / 1.100× | C slower than best against node only; LLVM within its allowance (1.62× and wider, from the LLVM spread) |
| `256fac685309` | 23.1.7 | 20.6 → 26.8 | 3596.9 / 3620.6 | 1.007 / 1.012 | 1.087× / 1.088× | C slower across comparators; LLVM slower against node, Bun JIT and ScriptC |
| `b0f4b864bd12` | 23.1.7 | 22.3 → 29.0 | 3627.9 / 3630.1 | 1.005 / 1.008 | 1.096× / 1.091× | C and LLVM slower across comparators |

Neither measured native backend (C, LLVM) received a SLOWER THAN BEST verdict for the `upcast` control in any sitting. In `sittings/256fac-clang-23.1.5/full.md:40`, nts JVM against ScriptC is SLOWER THAN BEST (ratio 1.22060× against an allowance of 1.19163×), and the C and LLVM Bun AOT comparisons show RATIO LOSS; none of that bears on the native `face-fields` finding. Its backend-time factors, the range over the four comparators:

| Sitting | nts C | nts LLVM |
| --- | --- | --- |
| `256fac685309`, clang 23.1.5 | 1.015–1.055× | 1.032–1.082× |
| `256fac685309`, clang 23.1.7 | 1.025–1.066× | 1.024–1.073× |
| `b0f4b864bd12`, clang 23.1.7 | 0.997–1.036× | 1.007–1.055× |

Under each clang, `face-fields` measures 3597–3662 ns, the row's ordinary time, and none comes near the 12-26 band. The own-best of 3309 ns has not been reproduced by any measurement outside 12-26. The next nightly's `face-fields` row is expected to flag again against that best until #1628 decides how an own-best is qualified.

## Evidence

Paths are relative to `~/.cache/nts-scratch/1831/`.

| Path | SHA-256 |
| --- | --- |
| `emit/ab914b89e745.c` | `00cc6c5908408183fead1e3a04a471d5bbcdfaf93095f89d46ccef7abfaf0faf` |
| `emit/256fac685309.c` | `00cc6c5908408183fead1e3a04a471d5bbcdfaf93095f89d46ccef7abfaf0faf` |
| `emit/ab914b89e745.llvm` | `2e20368d6dd62b0dff6fceaad8912ecfd1fffd0fd63af1875233089e89ad9dcd` |
| `emit/256fac685309.llvm` | `2e20368d6dd62b0dff6fceaad8912ecfd1fffd0fd63af1875233089e89ad9dcd` |
| `emit/ab914b89e745.hir.c` | `fe44728b994b658e14624b5424ee312ee9aa0e2ad6d62a61c78814f23d6deadb` |
| `emit/256fac685309.hir.c` | `fe44728b994b658e14624b5424ee312ee9aa0e2ad6d62a61c78814f23d6deadb` |
| `emit/ab914b89e745.hir.llvm` | `1fd1c3172645f69329dccfc8bbca73b6b2e774a2f2dc3612f47e2235a4077935` |
| `emit/256fac685309.hir.llvm` | `1fd1c3172645f69329dccfc8bbca73b6b2e774a2f2dc3612f47e2235a4077935` |
| `nightly-256fac/face-fields.row.json` | `c919f48c7c657fb94e2dc3e0383fc6d9e580cf69cc23ed65ce7e3f6828d6c269` |
| `nightly-256fac/face-fields.nts` | `a9d8163fd162929fff4e3786ad73ec709f1cb826b13edccf8290a8ddbb22c839` |
| `nightly-256fac/face-fields.ntsllvm` | `c54248c56510d0a650d8ec16f1d02d6f906ae3a5e812d5961ff57103a7a7fe92` |
| `nts-bench-256fac` | `a18d08f8806881dbeb105e13c7d538d4bc5e9a7b3a37d9c6c9cbae3bd036c634` |
| `counts-paired.sh` | `8b2136b475c00390b63290a7a391d036b59c5baf9e741684049fba17d54ef7ae` |
| `logs/counts-paired.log` | `4e2fe9edec954ff216d8bb535078deeea18b365084845aca02806e5ad055991a` |
| `counts-256fac/23.1.5-1.log` | `01cd92a6c41c5dbdd50926ed63234b05d84447b7373a97b8d02fe5baa8526469` |
| `counts-256fac/23.1.5-2.log` | `45b7b62f78e2bd1e7fde8bc85d3bae89f4accaf9c7851b2d762804f48c5722a4` |
| `counts-256fac/23.1.5-3.log` | `2022bf05bc76b97b83344f7d0632ce06e87e25eeec0b1c6b244fb516cfa7f0ea` |
| `counts-256fac/23.1.7-1.log` | `98d6a82c5f74bb6dffca9fc2b4c99041c0a192e4087d165edda307f11f6afc2f` |
| `counts-256fac/23.1.7-2.log` | `6ee43ffb698b39fe89f5c5f484799384163d940e72d4efb6c4a8c09dc3065a56` |
| `counts-256fac/23.1.7-3.log` | `9fe81fff4738a7835ee9c7e8c516b89a0754307c51c656a360b26ae88cc7f4f1` |
| `counts-256fac/out-23.1.5-1/face-fields.nts` | `77cfcbcedfa4a967241375e0ccea9973825d04af8e19fc2d5ae9fd3dbb38b099` |
| `counts-256fac/out-23.1.7-1/face-fields.nts` | `7f90ac099c7738a855adf1a427387de04078b63f373227e1de8a41c0f2b2c36e` |
| `manual/build.sh` | `329d1b6333e92a25a380040f80f5fb167770d5a86915c8d36b6ccb228ea30dbb` |
| `manual/out-23.1.5/link-c.v` | `74f6927d2d7aa8901c61975b811239bd4fad79027f0ca3bc889d4dcdb9ec1dab` |
| `manual/out-23.1.5/clang-version.txt` | `a75c0ba8ded544e04a2b092b58685d51d6fc6eb9e1aea7789d670d87194ffb97` |
| `manual/out-23.1.7/clang-version.txt` | `2298bf7fd0d6365a204165b04bdd92f2a90b531c91fb3322c1d5b63330b017e4` |
| `manual/full-nts-23.1.5.s` | `df5e3f84265c70dd5ce5366daa2783aaa82533acf7a3a2500fb81adab59b9cd4` |
| `manual/full-nts-23.1.7.s` | `2d96bca5a165ecd00499abff1f198fffc04f2885a4d42f5aa3e8414e5ed4cceb` |
| `manual/full-ntsllvm-23.1.5.s` | `0442683e45a733bad70d5552dd3bf2c86d0bf84cfb68136d2d50260ba1ddc5dd` |
| `manual/full-ntsllvm-23.1.7.s` | `ea43db1530ea9d0677181e4e18fbe8591a31bfdf7346ccddf988f625c4a4ca77` |
| `manual/dis-nts-23.1.7-work.s` | `c4f92dccaf804eadd09a4262003c6ab59c6967ff6d31fad0b3e9f4b10fedab5d` |
| `manual/dis-ntsllvm-23.1.7-work.s` | `e2bd24bb99b270f01989d0030ae5e71bf522a4b1f4c5f555a2e7434fe894f9c6` |
| `sweep/one.sh` | `1c2338faf83a79a0210c547b46f15d6d7534d293dea2182cd16e661cf6cf1a25` |
| `sweep/result.txt` | `a6ddc1aa3802d870a7fe4c72205491f2222d06d92a792f01d7c8eb2335d4b5ec` |
| `sweep/unfinished.txt` | `92a8d95dbd78359cfe83cd904222f2b37531679def5a9211f9b86a66139e2fa8` |
| `manual/ab.sh` | `6b8aed7017303bf4ba6e806c92e35336fc3be0fe5c76d0be4b5e6f344e91ee70` |
| `logs/ab-1.log` | `089783d4ef6666c90e7a9ecb043e527e1f2feeed4227aaeeecb8e6d4bb20eef7` |
| `night-norm-order.py` | `348ada8f67bd64a642572f569f47635d41688ec392bbc2db56ca8fd6f1d906c0` |
| `runs/window-order.txt` | `cfaa41445f899e706f6488bea1f8eb4b9fc9cb20e683328e85deebf3abf52012` |
| `night-norm.py` | `055cc2d24a196065166e96b19f0f9080c10d95c2ee22414483ab48375d0d9f2c` |
| `runs/window-12-26.txt` | `20b4b6c5b3b708a25e886ec8818bb080a793b8b44104d4978ef0014695400273` |
| `runs/face-fields-history.txt` | `2aa64ac575f88d697ca9cc16aa5bb475b22d14f031ed5a76091fcc1299c26887` |
| `logs/count-main.log` | `3c39497ff07c3f7583a173099e7ef25d5de0d3a04958f5e5206e21f226e6bfee` |
| `nts-bench-b0f4b864` | `03539bd03998a5ae998acacb12ef4d2de2391516f23342f0743ee29d7f501226` |
| `sittings-paired.sh` | `3078c0c92c53c6cbd922313470969400f50e2d0553065b0b67dcbd7d391e56b0` |
| `verdicts.py` | `1c658904eda0ceb6cc052e91f68fda3311082021fd0328596d8dd3e51febd03f` |
| `sittings/256fac-clang-23.1.5/2026-12-28-256fac685309-39061de1aadc47898ba804fa00016182-sitting.json` | `c58bbef4882f167fd6a074444d6a66818c502a8b4c2a48200600c9b5c30ce223` |
| `sittings/256fac-clang-23.1.5/full.md` | `f7c1e123c3ef08c02276501d28a1e90ef9556a0911af366a0d39d983113d5b9a` |
| `sittings/256fac-clang-23.1.7/2026-12-28-256fac685309-e776db8e128546fd85da8d3240a4c3fe-sitting.json` | `674e4cedb06b10ac20d72cdb0e99bb9ebf0edbe100acd5fa5336100111907989` |
| `sittings/256fac-clang-23.1.7/full.md` | `d6b07a75bb20bfde0f2ea19c1cd30ffd42eb71ff5dee4c44f744efe6a958a3c3` |
| `sittings/20261228T1052Z/2026-12-28-b0f4b864bd12-255c33af1c8d4a4392673b10bf3bf9fa-sitting.json` | `3113112b27d64007ad3ebfb26920f8e1e81436fceb67de0f002a74e94e6c9c25` |
| `sittings/20261228T1052Z/full.md` | `4b19160773d5561a738203c7166e87a241d5d64376c224e2865b9aa4ac53c3f8` |
| `sweep-categories.txt` | `21b18e96f8124327b55ebb2197ec5dc37fe0b8824d95834e35ab138c7ba0b46d` |
| `SHA256SUMS` | `44be93b4d3eeb7b53955a91d02882d2073c96382f2e3652a58b298144b4ed1f0` |
