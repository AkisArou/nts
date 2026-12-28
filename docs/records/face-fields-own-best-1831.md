# face-fields: the own-best was set in a two-minute fast window, and the 12-27 time is the row's ordinary one

The 12-27 nightly at `256fac685309` flagged `face-fields` slower than its own best on nts C and nts LLVM. The flags were backend time 1.108× and 1.086× against the 12-26 nightly at `ab914b89e745`. Neither the 38 commits between those nights nor that day's host toolchain update changed the program that was timed. The 12-27 time is the row's median. The 12-26 own-best was measured inside a window of about two minutes. In that window the two rows before `face-fields` ran 8–10% fast in every column, and `face-fields`'s own nts C and LLVM cells ran fast by the same margin. A locked sitting at main measures the ordinary time again. Qualifying nightly timings and own-bests by machine conditions is [#1628](https://github.com/AkisArou/nts/issues/1628), which carries this evidence ([comment](https://github.com/AkisArou/nts/issues/1628#issuecomment-8147025788), [correction](https://github.com/AkisArou/nts/issues/1628#issuecomment-8148036053)). No nts task follows from this row. [Measurement task](https://github.com/AkisArou/nts/issues/1831)

## The program is the same at both pins

The four outputs below were made with each pin's full-check compiler (`~/.cache/nts-pins/<sha>/nts`) on `benchmarks/cases/face-fields`, with `--rc` and the corpus `tsconfig.fixtures.json`. Each is byte-identical at both pins. The 12-27 nightly compiled `face-fields.specialized.c` and `face-fields.specialized.ll`, and those files are the same bytes as the `emit-c` and `emit-llvm` outputs. Between the pins, `runtime/`, `benchmarks/common` and `tooling/bench/src` have no diff. So the count at both pins is the same by construction, and a count bisection has nothing to find.

| Output | SHA-256 at both pins |
| --- | --- |
| `nts emit-c --rc` (= nightly `specialized.c`) | `00cc6c5908408183fead1e3a04a471d5bbcdfaf93095f89d46ccef7abfaf0faf` |
| `nts emit-llvm --rc` (= nightly `specialized.ll`) | `2e20368d6dd62b0dff6fceaad8912ecfd1fffd0fd63af1875233089e89ad9dcd` |
| `nts hir --prepared --backend c --rc` | `fe44728b994b658e14624b5424ee312ee9aa0e2ad6d62a61c78814f23d6deadb` |
| `nts hir --prepared --backend llvm --rc` | `1fd1c3172645f69329dccfc8bbca73b6b2e774a2f2dc3612f47e2235a4077935` |

## The host clang update changed no instruction

On 2026-12-27 at 17:38 +0200 the host moved clang, llvm, llvm-libs and lld from 23.1.5-1 to 23.1.7-4, glibc from 2.44+r78 to 2.44+r95, and perf from 7.3.4 to 7.4. The 12-26 run records `clang version 23.1.5` and the 12-27 run records `23.1.7`; the 12-27 nightly started at 18:11Z, after the update. The nts C and LLVM columns pass through host clang (`-O2 -flto=thin -march=x86-64-v3 -falign-loops=32` and a ThinLTO link), while nts JVM, node and Bun do not, so clang was the first candidate.

The 23.1.5-1 packages were unpacked from the pacman cache into scratch, and wrappers set `LD_LIBRARY_PATH` for clang and clang++ only. The verbose link names the gold plugin that was loaded, `clang-23.1.5/usr/bin/../lib/LLVMgold.so`. The nightly's own receipts from `face-fields.row.json` were then replayed under each toolchain. Under 23.1.5 and 23.1.7, the whole `.text` of both binaries is identical at the same addresses. The only difference is the ThinLTO `.llvm.<hash>` suffixes on local symbol names. `work` is 241 instructions on C and 252 on LLVM under each toolchain, with the same two `nts_alloc` calls and one `nts_release_counted` call. The 12-27 nightly binary's `.text` differs from the replay only in `.rodata` string offsets, because the include paths differ in length.

The same replay ran for every nts C row of that nightly: 185 `specialized.c` files, linked with the shared runtime and `main.cpp`.

| Rows | Result |
| ---: | --- |
| 121 | `.text` identical under 23.1.5 and 23.1.7 |
| 0 | `.text` differs |
| 61 | not linked by the shared replay for either toolchain: entry is not `work` (ares6 and others) |
| 3 | stopped unfinished: `jetstream-ai-astar`, `jetstream-flight-planner`, `jetstream-stanford-crypto-aes` |

This update did not change emitted native code. A future toolchain update needs the same check before its own-best flags are read as code changes.

## Identical code times the same under both toolchains

A locked, interleaved timing ran on CPU 4 with sibling 5 quiet: `with-lock.sh --key perf-1831-face-fields`, seven rounds. It ran the replayed binaries under both clangs, each against both glibc versions (r78 through its own loader), and the 12-27 nightly binary. Every arm agreed on checksum `410573a800000000`.

| Column | Toolchain | glibc | Median ns/op | Min |
| --- | --- | --- | ---: | ---: |
| nts C | clang 23.1.5 | r78 | 3596.6 | 3591.6 |
| nts C | clang 23.1.5 | r95 | 3594.3 | 3586.1 |
| nts C | clang 23.1.7 | r78 | 3609.0 | 3589.0 |
| nts C | clang 23.1.7 | r95 | 3605.6 | 3587.3 |
| nts C | 12-27 nightly binary | r95 | 3592.3 | 3591.1 |
| nts LLVM | clang 23.1.5 | r78 | 3591.8 | 3587.7 |
| nts LLVM | clang 23.1.5 | r95 | 3587.1 | 3584.7 |
| nts LLVM | clang 23.1.7 | r78 | 3589.9 | 3586.8 |
| nts LLVM | clang 23.1.7 | r95 | 3590.7 | 3588.8 |
| nts LLVM | 12-27 nightly binary | r95 | 3587.1 | 3583.6 |

The arms span 0.6%. All of them sit at the row's usual time, and none approaches the own-best 3309 ns.

## The own-best's window

In the table below, each cell is divided by that row's median over the 14 nightlies from 12-06 to 12-27, as stored on main. Load is the one-minute load before the row.

| Night, start | Row | nts C | nts LLVM | nts JVM | node | C++ | Load |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 12-26 09:35:09Z | `event-state` | 0.904 | 0.923 | 0.911 | 0.936 | 0.946 | 43.9 |
| 12-26 09:35:41Z | `exceptions` | 0.921 | 0.917 | 0.916 | 0.918 | 0.909 | 29.6 |
| 12-26 09:36:31Z | `face-fields` (own best) | 0.910 | 0.920 | 1.003 | 0.990 | 0.967 | 15.4 |
| 12-26 09:37:21Z | `fib` | 1.000 | 1.007 | 1.003 | 0.997 | 0.973 | 15.6 |
| 12-27 19:25:19Z | `face-fields` (flagged) | 1.009 | 0.999 | 0.992 | 1.004 | 0.993 | 27.8 |
| 12-18 17:05:29Z | `face-fields` | 0.924 | 0.912 | 0.925 | 0.917 | 0.922 | 7.8 |

Rows before and after the window sit within a few percent of their medians. Inside it, nts columns and comparator columns are fast alike, so the cause lies outside nts. The window closed partway through `face-fields`: its nts C and LLVM cells were fast, and its JVM, node and C++ cells were not. Its loads run from 15 to 44, so the one-minute load does not mark it. The 12-18 night shows the same speedup across a whole row at load 7.8. Across the other eleven nights, `face-fields` nts C ran 3572–3676 ns. The mechanism is not identified: a run record keeps load, memory and sibling ticks, but no clock frequency. A probe of effective clock under `with-lock.sh` on 2026-12-28 was refused because CPUs 4–5 were not quiet. On that day, between about 10:05Z and 10:25Z, `kswapd0` and `kcompactd0` were seen running on CPUs 5 and 4.

## Counts and the confirming sitting

`nts-bench --count face-fields upcast` at main `b0f4b864bd12`, on CPU 16, gave these net instructions per op:

| Row | nts C | nts LLVM |
| --- | ---: | ---: |
| `face-fields` | 98,586 | 98,587 |
| `upcast` | 113,713 | 113,708 |

`face-fields` matches the full check's accepted snapshot under the current count driver (`13502f65ff46`): 101,050,662 instructions over 1,025 operations on C (98,586.0) and 100,065,579 over 1,015 on LLVM (98,586.8).

A locked agent sitting followed at the same commit: `with-lock.sh --wait --key bench-session target/release/nts-bench --sitting …`. Load was 22.3 at the start and 29.0 at the end.

| Row | nts C ns | nts LLVM ns | node ns | Backend time vs own best (C, LLVM) | Verdict |
| --- | ---: | ---: | ---: | --- | --- |
| `face-fields` | 3627.9 | 3630.1 | 10096.0 | 1.096×, 1.091× | slower than best across comparators |
| `upcast` (control) | 5068.2 | 6153.7 | 10743.6 | 1.036×, 1.055–1.196× | no flag |

The sitting returns `face-fields` to its ordinary time, not into the 12-26 band. Identical code measured under the lock gives 3587–3630 ns, across the interleaved arms and this sitting. The own-best of 3309 ns has not been reproduced by any measurement outside that window. The next nightly's `face-fields` row is expected to flag again against that best until #1628 decides how an own-best is qualified.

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
| `night-norm.py` | `055cc2d24a196065166e96b19f0f9080c10d95c2ee22414483ab48375d0d9f2c` |
| `runs/window-12-26.txt` | `20b4b6c5b3b708a25e886ec8818bb080a793b8b44104d4978ef0014695400273` |
| `runs/window-12-27.txt` | `e8ce06ad004efce650da7d1d9a5706997f825d11a1a3329e227128bd6d058822` |
| `runs/window-12-18.txt` | `85bcf4b282616e3fc0c6af80a566e30dfbb79f1c58fb4dcd598396d6da72fa2a` |
| `runs/face-fields-history.txt` | `2aa64ac575f88d697ca9cc16aa5bb475b22d14f031ed5a76091fcc1299c26887` |
| `logs/count-main.log` | `3c39497ff07c3f7583a173099e7ef25d5de0d3a04958f5e5206e21f226e6bfee` |
| `nts-bench-b0f4b864` | `03539bd03998a5ae998acacb12ef4d2de2391516f23342f0743ee29d7f501226` |
| `sittings/20261228T1052Z/2026-12-28-b0f4b864bd12-255c33af1c8d4a4392673b10bf3bf9fa-sitting.json` | `3113112b27d64007ad3ebfb26920f8e1e81436fceb67de0f002a74e94e6c9c25` |
| `sittings/20261228T1052Z/full.md` | `4b19160773d5561a738203c7166e87a241d5d64376c224e2865b9aa4ac53c3f8` |
| `SHA256SUMS` | `66d18cbe1ee9528415ba9f7fe27f701c6c7288b2938f2c49507f3f9006634edc` |
