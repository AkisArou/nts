# Native stack checks: what they cost each row

Issue #885 makes unbounded recursion on the C and LLVM backends throw
JavaScript's catchable `RangeError: Maximum call stack size exceeded`. It used
to end the process with a signal. The contract and its decisions are in
[`docs/language/errors.md`](../language/errors.md). This record has the proof
the approval asked for and what each benchmark row pays.

## What runs where

- **Where the checks go.** The prepared program's call graph is split into
  strongly connected components (SCCs: groups of functions that can call one
  another in a cycle). A call is checked only when one of its possible targets
  is in the caller's own SCC.
- **What counts as a target.** A call through a closure or virtual slot has
  the slot's bodies as targets. There is one exception: a closure call whose
  receiver can hold only one closure has that closure's body as its target,
  which is the same resolution that later makes the call direct. Calls into
  the runtime that hand over a callback have the bridged bodies as targets,
  and a value handed to an external has the runtime's printers.
- **How many checks.** A must-analysis (a pass that marks a call as covered
  when every path to it already passed a check) leaves such a call unchecked.
  A call that some path reaches without a check keeps its own.
- **What a check does.** Its hot half is one compare of the stack pointer
  against a thread-local limit, inlined by LTO. Its slow halves are cold and
  `preserve_most`, so they keep the caller's registers.
- **A body nothing can catch.** If no handler in the program can catch the
  overflow, the check is a single `nts_stack_check_or_exit()` call that
  returns while there is room. This keeps LLVM's shrink-wrapping (which moves
  register saves off the fast path) on the frameless base case of a recursion
  such as `fib`.

## Compilers

| | Commit | `nts` SHA-256 |
| --- | --- | --- |
| Base (main) | `b7be170d69` | `94b4ad211eca5f80acf5b375c95f1f20d29c3046b388433f6bd0b2dc90cc7601` |
| Candidate | `e49529c221` | `0f6a1fde75f2f073a630c5b053a51ac77d819ee34beff6263367246f9a2e5984` |

Both are release builds. The base build comes from an archive of
`b7be170d69`, built in a target directory of its own.

## Checks run

| Check | Result | Evidence |
| --- | --- | --- |
| `inner.ts --no-agree` at `e49529c221` | fmt, clang-format, clippy, build and tests (1129 s) all PASS | `~/.cache/nts-scratch/885/slice1/inner4/inner.log` (`f7389b01ae7d27c7ec52a99531901197933e4e7b1b7009954bd18eab56b12333`) |
| test262 `language` | 7017/8405 pass, reconciled, 0 regressed/changed/missing | `slice2/t262/language.out` (`0d99d876c05cca694f9a701318380611c0e469beee96142cd6115d4023ef951b`) |
| test262 `built-ins` | 895/1092 pass, reconciled | `slice2/t262/builtins.out` (`d9db23fa449a1eaa12ffd952b2b18fb850a9c1fda79bfd892b027f8fa1d2d070`) |
| test262 `annexB` | 9/12 pass, reconciled | `slice2/t262/annexb.out` (`fd7fe0c7d73b45db4b8aae4a7d0a23a83b34accb5d2ea8006b01ad93519e110d`) |
| test262 `staging` | 55/60 pass, reconciled | `slice2/t262/staging.out` (`ad7a1335131dca3739ec316f85ac4401127024b49711be17c8db7268c6468ed9`) |
| test262 `harness` | 17/17 pass, reconciled | `slice2/t262/harness.out` (`89a8d4c2983b835920e19e51b490cac83077a2569c303e7171ba01f4bdfa90f7`) |
| A probe of `tests/programs/a-stack-overflow-is-a-catchable-range-error`: its `cases.ts` with `bounded()`, `overflows()`, `overflowsInHandlers()` and `asynchronous(8)`/`(NaN)` printed, candidate | C and LLVM stdout equal to node's, exit 0 | `slice2/fixture/cand-proj/.probe/{node,c,llvm}.out` (all `0b942e30787e409242ffb0fadfdf19ccda6880031ec101b06318578457e74096`) |
| The same probe on main | C and LLVM abort with status 134, `nts: refused: the call stack is exhausted` | `slice2/fixture/base-proj/.probe/c.err` (`ae8d5455487550537db679fe5d1616475e660c00bdf2a93e6321f95bc9851ce9`) |

The committed programs fixture exports only `bounded()`, which passes on main
too: it is the control. The overflowing calls are guarded by the outcome
fixtures of the review, below.

Scratch paths are under `~/.cache/nts-scratch/885/`.

The probe's cases include a recursion through an implicit `toString`, a
getter, a `sort` callback, handlers and async bodies. The addon test
(`build::an_addon_overflowing_the_stack_throws_a_range_error_on_every_thread`)
loads one addon on node's main thread and in a worker, and both raise
`RangeError`. It ran in the inner run above.

## Instruction counts, every row

Both compilers ran `nts-bench --count` over every row on CPUs 0–3 and 6–31,
with the 1-basis-point band for nts C and LLVM. The machine was shared with
other agents' work at load 40–80. The files compared are:

- base `slice2/base/count.out` (`946e6d51675ab1972f8ce4709b86abdced774ace083769d7ac2da4dea0cfaea0`);
- candidate `slice2/cand/count.out` (`fb5449127f31f9d3cafea2cb868c4bd1193aea87d741098d87eedc0922dfec26`);
- the pairing `slice2/pair.tsv` (`aba4de0bf2055182cf661df84433211507673d42a3b38689eb6ef4b01d55f730`).

The pairing projects each row's standing against node by scaling the nightly
`results/benchmarks/full.md` ratio by the count ratio.

### Reruns

Under that load, node's own count failed on some rows: the count driver's
assertion `invalid one-operation net instructions`. The bench then drops the
whole row, nts columns included. Those rows were counted again three times:

- `slice2/rerun1/{base,cand}/count.out`
  (`bfe5fba6a95f0ec7351b609fb3ff3cd9e308b3beae6a9b2d87cf4eec1bf9a0fb`,
  `76b597439e1240842ad5dca277e6a5b2af6b33e3117fe557c26c188c87df4b98`);
- `slice2/rerun2/{base,cand}/count.out`
  (`d2232bd8813d2778aa89934e6e0f6671c7c6b3906ab024f3dee1e042a20360a8`,
  `dff44ced5420fc31d5001ead082e2f0a67d12b1cbde20e3500eede61511fd29c`);
- `slice2/rerun3/{base1,cand1}.out`, awfy-list only
  (`c575218dde2b56f091e150820084cbea71f03790701fdb0c0e110c8064da1497`,
  `66df6e503c956bbde0939a8b34b319f59b60ffe0e1e1cb112b1856dac43e541f`).

`~/.cache/nts-scratch/885/tools/merge.py`
(`90d5cc3e567789251052815c0f9f953a276b6b27830ced93f86fdf7ef307c6ee`) takes
each side's count from whichever run has it. Where two runs of one compiler
both counted a row, they differ by at most 15 instructions, except
symbol-keyed-map (below). The merged table is `slice2/merged.tsv`
(`ce6278d6a33ec701377b282763d4bafeb5f2a56d136a39741bb978cd6757a5b4`).

| Outcome, per row and backend | Count |
| --- | ---: |
| Within the 1-basis-point band | 208 |
| Higher | 15 |
| Lower | 0 |
| Refused or not comparable on main as well | 118 |
| Launch rows (`rss-*`, `startup-*`): timed under the lock, never counted | 24 |
| Counted on one compiler only | 9 |

Five rows lost node's count on one compiler in every run: case-convert,
checksum, event-state, parse-int-default, and module-loop-plain (LLVM only).
For each, the C (`emit-c --rc`) and the LLVM IR (`emit-llvm --rc`) are
byte-identical on both compilers, with no stack check. So the count cannot
move. The emitted files are in `~/.cache/nts-scratch/885/ident/<row>/`.

| Row | `program.c` SHA-256 | LLVM IR SHA-256 |
| --- | --- | --- |
| case-convert | `f91470393c55503578d2d9b2c67878416209cb0f4e274c59b0ba5d50b89588d4` | `d6ce772de0f16625336d9dc09ff7998dc0a60eed43963e9168b643f0a864a664` |
| checksum | `651b67c0d41193509d932699f605d86e91a4465ee4e63fdaf6ae6912ae4765f5` | `986e2bf5efa4a51bfdc72726a8e0496833a4499131da9506bef6bac1f70866d5` |
| event-state | `e7fd8f789ad711a0108ab5bc7582e018a6d60d34c3183b977071bb0773314031` | `d55af34974ee53e20574aa30b6f2ef6fdec6ba371f589555c6cdceacb68e819e` |
| parse-int-default | `09fc67c0f680594067ee8529dea19e31fd2ee691adde8aedbb55faedb33e45f4` | `d980c1940ff802cca19e1324fc2071c1b2e969d23ab5d64607921ce2a4f2913c` |
| module-loop-plain | `346382a68d7c59d3be3e2fa7fecce1d0587328c76fc1b6fa8767463b2703e295` | `93cb1df5548fe4fc5aaacd3d01c79a2c2732e42c7de1b8988cad311c8b6aed68` |

### Rows outside the band

| Row | Backend | Base | Candidate | Ratio | vs node now | Projected | Flips? |
| --- | --- | ---: | ---: | ---: | --- | ---: | --- |
| fib | C | 6356233 | 6674040 | 1.0500 | 0.294× WON | 0.309 | no |
| fib | LLVM | 6356231 | 6674040 | 1.0500 | 0.309× WON | 0.324 | no |
| tree-teardown | C | 597435 | 626011 | 1.0478 | 0.495× WON | 0.519 | no |
| tree-teardown | LLVM | 597436 | 626012 | 1.0478 | 0.518× WON | 0.543 | no |
| awfy-permute | C | 280848 | 295328 | 1.0516 | 1.175× LOSS | 1.236 | no, already losing |
| awfy-permute | LLVM | 275808 | 293908 | 1.0656 | 1.201× LOSS | 1.280 | no, already losing |
| awfy-towers | C | 677920 | 686110 | 1.0121 | 0.734× WON | 0.743 | no |
| awfy-towers | LLVM | 645095 | 653285 | 1.0127 | 0.716× WON | 0.725 | no |
| awfy-list | C | 284079 | 287689 | 1.0127 | 0.760× WON | 0.770 | no |
| awfy-list | LLVM | 284079 | 287687 | 1.0127 | 0.698× WON | 0.707 | no |
| awfy-queens | C | 266553 | 268793 | 1.0084 | 0.511× WON | 0.515 | no |
| awfy-queens | LLVM | 266548 | 268788 | 1.0084 | 0.515× WON | 0.519 | no |
| clbg-binary-trees | C | 53447178 | 53770771 | 1.0061 | 0.729× WON | 0.733 | no |
| clbg-binary-trees | LLVM | 53447174 | 53770767 | 1.0061 | 0.711× WON | 0.715 | no |
| symbol-keyed-map | LLVM | 504839 | 558085 | 1.1055 | 0.393× WON | 0.434 | noise, below |

No row moves from beating node to losing.

### Rows the approval named

| Row | C ratio | LLVM ratio | Note |
| --- | ---: | ---: | --- |
| clbg-binary-trees | 1.0061 | 1.0061 | still 0.73×/0.72× of node. Its tree stays in one call region: only the overflow error is detached from the region (`nts_region_detach`), so a raise that may escape no longer gives up the region |
| tree-teardown | 1.0478 | 1.0478 | the check keeps `tree.left` borrowed; the residue is the check itself |
| awfy-list | 1.0127 | 1.0127 | still 0.77×/0.71× of node; checks in `Element.length`, `makeList` and `tail` |
| uniform-callback | 1.0000 | 1.0000 | no check: the callback is not in the caller's SCC |
| closure-merge | 1.0000 | 1.0000 | was 15× in the first slice |
| optional-chain | 1.0000 | 1.0000 | was +42% in the first slice |
| module-closures | 1.0000 | 1.0000 | was 5.5× before closure calls were resolved |

**uniform-callback costs nothing.** Its callback is called through a closure
slot whose bodies do not call back into the caller. So no call in the row
closes a cycle, and no check is emitted.

**symbol-keyed-map is noise.** Both compilers emit byte-identical C and LLVM
IR for it, with no stack check. Its count still moves between runs of one
compiler: the candidate's C count was 538644, 485396 and 498718 in three runs
(`slice2/rerun2/cand/skm{2,3}.out`). A reference key is hashed by its address
(`nts_hash_mix((uint64_t)(uintptr_t)nts_value_reference(key))` in
`nts_runtime.c`). ASLR moves addresses on every run, so the map's probe
sequence changes.

**Other failures are the same on main.** `octane-navier-stokes` fails to build
on both compilers with the same clang error the nightly
`results/benchmarks/full.md` shows: an incompatible pointer type assigning a
closure. The rows marked UNAVAILABLE are refused by both compilers.

## Where the remaining cost comes from

Each row outside the band pays the hot half of a check (a stack-pointer
compare and a branch) on calls in a short recursive body. The emitted C
(`emit-c --rc`) shows where the checks land:

| Row | Recursive body | Checks per run of the body | Bounded by |
| --- | --- | --- | --- |
| fib | `fib(n - 1) + fib(n - 2)` | 1: the second call is covered by the first | `n`, decreasing, but from an open entry: `fib` is exported and called with a volatile seed |
| awfy-permute | `permute(n1)`, then the same call in a loop | 1: the loop's call is covered | `n`, decreasing from 6 |
| awfy-towers | `moveDisks(disks - 1, …)` twice | 1: the second call is covered | `disks`, decreasing from 13 |
| awfy-list | `makeList(length - 1)`; `Element.length` over `next`; `tail` of three `tail` calls | 1 in each | `makeList` by `length` from 15, 10 and 6; `length` by the list; `tail` by the lists it is handed |
| awfy-queens | `placeQueen(c + 1)` inside the loop over rows | 1 per call: no earlier call covers it | `c`, rising from 0 to 7 |
| tree-teardown, `build` | `build(depth - 1, …)` twice | 1: the second call is covered | `depth`, decreasing |
| tree-teardown, `sum` | `sum(tree.left)`, `sum(tree.right)`, each under its own `if` | 2 at a node with both children: a path that skips the left call reaches the right one unchecked | the tree's depth |
| clbg-binary-trees | `bottomUpTree(depth - 1)` twice; `itemCheck(node.left)`, `itemCheck(node.right)` | 1 in each | `depth`, decreasing; `itemCheck` by the tree's depth |

awfy-permute, awfy-towers, awfy-queens, awfy-list's `makeList`,
tree-teardown's `build` and clbg-binary-trees' `bottomUpTree` recurse on an
integer that moves strictly toward a base case from a closed entry. The
held elision task, #1171, proves such a bound and removes their checks. C
runtime helpers that recurse are #1170.

fib's integer decreases too, but anything can call `fib`, with any `n`. Its
elision needs a test at entry that `n` is small enough, which would choose an
unchecked copy of the body. The same task decides whether that is worth the
code.

The walks over a tree, `sum` and `itemCheck`, are bounded only by the data's
depth, which needs a proof about the data, so they keep their checks.
`sum`'s two calls run at the same stack depth, so one check at the body's
entry would cover both. It would run once at every node, leaves included,
where today an inner node with two children runs two checks. Which costs less
is for the elision task to count.

## Review fixes

The review of `56b01b855a` asked for six changes. They are in `8b60e4fa06`.

| Finding | What changed |
| --- | --- |
| A test of a caught value folded to `false` | Class tests are pruned after the stack checks, in preparation, not at the end of lowering |
| The fixture cited as matching node was a probe | Two outcome guards on C and LLVM, and the probe relabelled (above) |
| The addon's thread-local model was not stated | The default model kept, stated in `errors.md` with its counts, and #1174 filed; the second review's ask for a failing load is answered below |
| The memory test was weakened | The carried case's exact assertion restored; the gap it met filed as #1173 and pinned by a test of its own |
| A stale `outcome.json` | Deleted |
| Tail calls that loop forever | Left to the coordinator: `errors.md` keeps a tail call a loop |

**Why preparation, not lowering.** Lowering pruned a class test to the
classes the program lays out. A program that never names `RangeError` had no
such class, so `e instanceof RangeError` on a caught overflow folded to
`false`, and `(e as Error)` failed its cast. The stack checks lay `RangeError`
out, and they run in preparation. Lowering cannot know beforehand whether
they will: a recursion through a `sort` callback has no named cycle in its
graph. So the prune runs right after the stack checks.

### The new guards, against main

Each guard runs through `probe.sh`: the emitted program, built with clang
`-O2` and LTO, run beside node. The `-llvm` twin of each guard ran in the
same probe.

| Fixture | Candidate `8b60e4fa06` | Main's pin `927c10eec4d8` | Evidence (`review/fixtures/`) |
| --- | --- | --- | --- |
| `a-caught-stack-overflow-is-a-range-error-no-source-made` | C and LLVM equal to node | Status 124 at its time bound | cand `2875245609055b01503465868c3eaa51003e3a21a7d9dfc06122bd2a04750663`, main `fbf6e1a2e43ffb5e654b3816a3ef311c19f10e6ae0a644613240491ddad7a4c4` |
| Its control (a source-made `RangeError`) | Equal to node | Status 124 | cand `28a812b213245c5a007780e6cc5a085730a81fd845d04f64297626d15e9a03dc`, main `a2f2dcfd523036c27514216f2652397498c3079b3968fee17820f6fdf418f3f9` |
| `every-stack-overflow-route-is-caught-as-node-catches-it` | C and LLVM stdout equal to node's | Status 134 at the first overflow | cand `ff47cad27ec45c0e800a1cf97df58ea1e07158bd0977f6caa24c47506e285c70`, main `ad1e65bb7331515906b0cdad5e392472a555a9cb9951a123f06755af0285b232` |
| `unbounded-recursion-in-a-whole-program-is-killed-by-a-signal` | Status 1, as node | Status 134 | cand `a087a90ee6adf8481d11c660d32d3da781a97232fb03ab741f7158c0e4ce0d91`, main `b1ffa552128f78705edf302fb0176875aaa3580d2216eebf412f2d19cbc654bd` |

On `6344ffb87a` the first fixture printed 2, the cast's assertion text, 2 and
`false false`, while its control agreed with node. That is the defect, with
one difference between the two programs.

### The addon's thread-local limit

`fib(27)`, per call, in `instructions:u` on CPU 4 under `with-lock.sh --key
perf-count`. Main's build calls `fib` once, because LTO hoists the pure
call; the candidate's check keeps each of its ten calls.

| Build | Base `b7be170d69` | Candidate | Ratio |
| --- | --- | --- | --- |
| Executable | 6.53 M | 6.70 M | 1.03× |
| Addon, default TLS model (shipped) | 6.54 M | 13.38 M | 2.05× |
| Addon, TLS descriptors (`-mtls-dialect=gnu2`) | 6.54 M | 8.61 M | 1.32× |

Evidence: `review/tls/counts.csv` (`22570fbb9b511cc3825943b196bd7bbd0603c088df59c57cbde286c1cf23c413`) and `review/tls/counts2.csv` (`dd7886aaa7f1f0b865e4a9976ba6f6365d3821fb308ba113f5513031c3e63164`).

`initial-exec` would make the addon's read as cheap as the executable's.
The approved design named it. Shipping the default model instead is a change
from the approval, made for a risk, which the second review asked to see
shown:

- An `initial-exec` variable marks the whole library `STATIC_TLS`, so its
  entire thread-local block, not the one variable, must fit glibc's fixed
  static TLS surplus. The fib library built from the runtime without LTO
  (`nts_stack_limit` made `initial-exec`) has a 544-byte block (`0x220`).
- A C host that `dlopen`s copies of it, with glibc 2.44, loads three. The
  fourth fails with `cannot allocate memory in static TLS block`
  (`review/tls-ie/c-load.out`, `9e18fcb2bc81f6a2048a2baa4a344cb177e4fdfc24dcc8fea3334b77d1eb6b0f`).
- node 26.13.1's `process.dlopen` loads sixty copies. Each one fails only
  at `did not self-register`, after the load succeeded
  (`review/tls-ie/node-load60.out`, `e8725f219369a688456779dd82810c9138ee333e643bb7ec2a1ffa504d3bc72f`).
  Why node has room the C host lacks is not established.

The risk is therefore shown for a library that a C host loads, and not seen
in node, the only host of an addon. Whether an addon takes `initial-exec`
(1.03× on this row, against 2.05×) while a shared library keeps the default
is #1174's decision. It is the coordinator's to weigh. Library:
`review/tls-ie/libie.so` (`bfc6da3a49c540568bc6673c48ba14a55f2fe7c46653bca594a0907c089d3553`).

### Proof at `8b60e4fa06`

| Check | Result | Evidence (`review/`) |
| --- | --- | --- |
| `inner.ts --no-agree` | fmt, clang-format, clippy, build, tests (655 s) all PASS | `inner/inner.log` (`593c65df7ef742380acec0a44d2f921e7903fd72e766cb45bf9cbb25811d910b`) |
| test262 `language` | 7017 pass, 0 regressed/changed/missing, reconciled | `t262/language.out` (`87ac54d9b67a5840e91a166fd14aa85572fe0ede5139ca903315e4e4d5af7959`) |
| test262 `built-ins` | 895, reconciled | `t262/builtins.out` (`a04978af77a5b542603542fc5255257670a1a87c0a841e481e64663740fa5731`) |
| test262 `annexB` | 9, reconciled | `t262/annexb.out` (`610aefa224f57d247746a912fe0d20c5ab345a6537934c2528e23be25589df89`) |
| test262 `staging` | 55, reconciled | `t262/staging.out` (`93ded926af79d1c0ecd85bbb0014b8f49fc529db377462b9659a54b62c21da88`) |
| test262 `harness` | 17, reconciled | `t262/harness.out` (`762254fbe42ab909109fd89d6852d9b8ef4b5575e7ee6cadfe4eb3368f0d9cd8`) |

The compiler measured is `nts` SHA-256
`0147afc949f91e45c65a1a32f9dcf3abb814528bb2ae5fcf28307d16729dcd1e`.

**The benchmark counts above still hold.** Every row's `emit-c --rc` C and
`emit-llvm --rc` IR from `e49529c221`, the candidate the counts measured,
was compared byte for byte with `8b60e4fa06`'s:

- 185 rows are identical on both backends, so their counts cannot change.
- jetstream-offline-assembler is refused by both compilers alike, with
  invalid HIR (`BrokenBase`).
- jetstream-lebab-wtb was skipped: it is the compile known to take more than
  40 CPU-minutes per backend (#1163).

No row differs, so no row was counted again. Evidence:
`review/emit/summary.tsv` (`717a893442974f81f8583c6f8f154ba670330d8b90adc1c709d148fb3fef8009`)
holds the first pass. `summary2.tsv`
(`65c8bbc32f6e06e5f407ba4646ddb23d0b892303cb064671db956c49603085e9`) and
`summary3.tsv` (`34ede7ab47a448f0fa042db8a4d7a597a5cddd477e3ca03dd2c1d755dec76302`)
rerun the rows whose first pass lost their repo-relative imports or
tsconfig in the copy.

## Second review: the class in lowering

The second review found that moving the prune fixed one decision and left the
cause. Lowering decides each class's printer, tests, identity and record
parent from the layouts it has at its end. So `String(e)` of a caught
overflow refused ("String() of `RangeError`, whose type says nothing about how
it prints"). Lowering now lays out the provided `RangeError` in every program,
through the `provided_class` path a builtin's thrown error takes. The stack
checks look it up, and the prune is back where main had it.

### Guards

Probed as above, with the compiler at `65d0c18e91`'s source (`nts`
`c74c69b57e65db33a6e5b73952c84b3b20a25adf73696006fe3b89cec1eef60b`), round 1's
`8b60e4fa06` and main's pin `927c10eec4d8`:

| Fixture | Candidate | Round 1 | Main | Evidence (`review/fixtures2/`) |
| --- | --- | --- | --- | --- |
| `a-caught-stack-overflow-prints-as-node-prints-it-no-source-made` | C and LLVM equal to node | Status 134, the refusal above | Status 124 | cand `35a1f1930f23a6e4997fb073778273049163f4863f543465844d8ce5b0d7167a`, r1 `4f045fb4ace52280db24a1bc9387c2209b24ee8adecafb8eac57e5470d0f1653`, main `5dae51d0a25e6a07a90e489d7c1e7ef831d905ed7dbbb16d7062d764f742ac5d` |
| Its control (a source-made `RangeError`) | Equal to node | Equal to node | Status 124 | cand and r1 `54f6514729f79bb7961bfb27de294571b0c2ddfa847eb2b5796e334a08a92f7c`, main `551853b61f0ece115fbd2e23b972787d61c7c555b984300b48674b320d318ac8` |
| `a-caught-stack-overflow-is-a-range-error-no-source-made` | Equal to node | Equal to node | Status 124 | cand and r1 `2875245609055b01503465868c3eaa51003e3a21a7d9dfc06122bd2a04750663` |
| `every-stack-overflow-route-is-caught-as-node-catches-it` | stdout equal to node's | Equal | Status 134 | cand `9a30d778a2c6ce979edd58e7706c0f63c9ec83940a45bb6e8b99e14a0cb126a5`, `run1/every-route-outs.sha256` |

### Emitted code against round 1

Every row's `emit-c --rc` and `emit-llvm --rc` output was compared between
round 1's compiler and the candidate. jetstream-lebab-wtb was skipped
(#1163). Evidence: `review/emit2/summary.tsv`
(`90dbfa92e03eaf70095a0c1dba500f35bb0031042e95703711d6151c8277406e`), and
`review/emit2/classified.tsv`
(`2141c4fe54e1fe5186ec2839fc928ab7ffa467e1ff64789fdc025eb139c743f2`) by
`review/classify.py`
(`2017609cf914d033c5269036d7095c03b305be39364e348eb7e798d0fffd84db`):

| Rows | What changed |
| --- | --- |
| 56 | Nothing |
| 118 | Only the class's own definitions, which nothing references: C type declarations, and in LLVM internal constants and functions nothing calls |
| 7 | The printer round 1 lacked, plus renumbering (jetstream-ai-astar, jetstream-unipoker, both raytrace rows, printer-erased), or an `Error` base layout (ares6-babylon, jetstream-json-parse-inspector). This cost is expected. |
| 4 | A loss: uniform-callback and its `-arguments` and `-default` rows, and module-closures. Their closures move from stack frames to the heap, and their closure arrays lose `ref_acyclic`. |

The 4 losing rows have a cause that predates #885. The cycle analysis treats
any erased field as reaching every layout, so `RangeError.cause` makes the
class cyclic, and every closure array reaches it through a fieldless closure
slot. On round 1's compiler, uniform-callback loses the same way when it adds
`new RangeError("x")` or a `class Box { data: unknown = null }`
(`review/uc/{a,b,c}`). #1179 fixes it at its cause: an erased field reaches
only what the program erases. A draft is at
`review/cycles-erased-draft-for-1179.patch`
(`13f1bf39d7f321115d70aa8f7b030808e66d85afddaa3ba11fc07d74d11e1752`). #885
waits on it. After it lands, #885 runs this comparison again, with counts for
the changed rows, to show the 4 rows back at round 1's code.

The second review also asked for a failing load behind the TLS reason. That
is answered in the addon section above.

## Third review: the class only where a cycle can close

Laying `RangeError` out in every program put its printer in every lowered
program and the class in every JVM program, and `inner.ts` was red on six
tests that guard exactly that (`hir_lowering`'s origins and roots,
`reachability`'s prune count, `native_scalars`, `dates`, and the JVM's
`thrown_message`). Lowering now asks `stack_checks::can_overflow` and lays the
class out only where its answer is yes. The question is asked of the lowered
program before its tables are complete, so it reads a superset of the
prepared program's calls: a call through a slot enters every body taking that
kind of receiver, unless its receiver holds one closure class, and a runtime
call handed an object enters every class's own `toString` the implicit-call
plan names. Preparation holds each cycle it finds to that answer on every
backend, and stops as a compiler defect, naming the function and the edge,
where lowering had none.

Building it found four more causes, each fixed where it lived:

| Found by | Cause | Fix |
| --- | --- | --- |
| A probe of a promise reaction | A reaction calling its handler read as any closure, so every closure was a cycle of its own | Both readings resolve a closure call by the one class its receiver holds (`fields::called_closure_classes`); `resolved_closure_calls` goes |
| `native_scalars`' enum override case | Preparation read a C function's callbacks from slot 0, which is a class's method in a program with an override and no closure | Each closure layout's `call` (`Layout::closure_call`) |
| `com`'s delegate case | Reading callbacks as every closure's body put checks into uniform entries a bridge never runs | The same |
| `jetstream-offline-assembler` in the emitted-code comparison | A module's own `class Error` was taken as the base of the provided errors (BrokenBase), now met by every recursive program in such a module | `provided_type_named` asks the snapshot's provided name; `type_named` goes |

### Checks at `a6b63e7336`

The compiler (`nts`
`ea5badb2c1eba8bd0844ab214209d059874571f073ab68916b22f66cf76326ba`) against
main's `dedfc16569` (`nts`
`16d5d833bca522641d53369962102fed9c5a8efcec66be89c77497ca5ab72f75`), evidence in
`~/.cache/nts-scratch/885/round3/`:

| Check | Result | Evidence |
| --- | --- | --- |
| `inner.ts --no-agree` | fmt, clang-format, clippy, build, tests (714 s) all PASS, the edge-kind tests included | `inner/inner3.log` (`210f028eacac9af6e9fa9d37652bda59d3fdaea64aef46d480f74dd07f4993b7`) |
| test262 `language`, `built-ins`, `annexB`, `staging`, `harness` | 7017, 895, 9, 55, 17; 0 regressed, changed or missing; reconciled | `t262b/language.out` (`d0676d5cc615a4eaf1e4d4a11c3d93903e0c0b8ed84c905e9a6e1aff6ac3c86d`), `builtins.out` (`e7c28379574916c982dac6861a760b2a6d096f06276aa965f6888a510c5cf23f`), `annexb.out` (`4ade5d192d367f30de1ae128e406ac0612fa36df9c47aa1615139f9ab42977ae`), `staging.out` (`94a79c821437a9c08418b08dde5ec6dfbef26de815d5108677b3527f048ff558`), `harness.out` (`29062049df4472385004e5f3ad29e6f0fc143b86693497def7f293b4c759f8df`) |
| The branch's 14 fixtures, C and LLVM against node | 13 equal to node; the nested array's text stops by name (134), as recorded (2d) | `fixtures/summary.tsv` (`c770dc92ab7e9fcd30508efeb143d654121551ff603d1ed5bbdb9028716c8b66`) |

### The invariant, over the corpus

Every project of `tests/programs`, `tests/outcomes` and `tests/memory` with a
`tsconfig.json`, lowered and prepared for C, LLVM and the JVM
(`census/census.sh`,
`7fd1de1333e3566aff074c8d2ca7cc8d5e108c535528fcc02089a3c26d1f1424`). 230
outcomes do not typecheck outside their runner, which supplies their
prelude; the benchmark rows are in the comparison below.

| Reading lowering asks | Prepared cycles lowering missed | Programs given the class | Already making their own | Neither | Evidence |
| --- | --- | --- | --- | --- | --- |
| Widened (this change) | 0 | 123 | 273 | 1404 | `census/rows.tsv` (`3fd420a2f67b297ecc9cd47dc5a2c487fab82eef7f77d58a19fb129e89bccabb`) |
| The prepared edges (counterfactual, throwaway `13d46c7c83`) | 8 | 51 | 273 | 1476 | `counterfactual/census/rows.tsv` (`3a33b314137925d3cabef5360e79eb2aecd6ac7ce4018c374dc107794eb71507`) |

The counterfactual's eight are a raising `toString` handing an object to the
runtime (`Printer`, `Key`, `Picker`), a closure's uniform entry not yet
written when lowering asks (`event-loop-timers`, `a-timer-under-node-types`),
and a raising copy's direct call (`PriorityQueue#insert@raises`). Of the
edge-kind probes, the two `toString` cases (a template literal and `String()`
through the runtime) fail under it; the closure-callback cases do not, since
both readings share one receiver resolution
(`counterfactual/probes.tsv`,
`2dd5b0cbae749ee4597c734c058ec0d1703e60e687b9a5bc5fcf60519f658d1b`). The
widening's cost is the 72 programs it gives the class beyond the
counterfactual's.

### Emitted code against main

Every row's `emit-c --rc` and `emit-llvm --rc` output, main against the
candidate (`emit-compare3.sh`,
`66e1531d898419f90a262bef81256c5fb260dc695eaac9f9b48418615d3303c9`;
`emit/summary.tsv`
`ad7b346da8a70e462b49532d525617ec325aa9918f58add684f41837a4c5c271`, classified
by `review/classify.py` into `emit/classified.tsv`
`103a4dd321975d964989bb3badfbdda4c133300090690c2fe7c766ecddc17da3`):

| Rows | What changed |
| --- | --- |
| 151 | Nothing, uniform-callback's three rows and module-closures among them |
| 8 | Only the class's own definitions, which nothing references: awfy-nbody, awfy-storage, generator-dispatched and upcast by the widening; lazy-collections, validatorjs, octane-raytrace and octane-splay by a lowered cycle preparation resolves away |
| 26 | The checks |
| 1 | jetstream-offline-assembler refuses on both for its own `Ctor_*` bases; the candidate no longer adds main's broken `TypeError` and `ReferenceError` bases to that list |
| 1 | jetstream-lebab-wtb skipped (#1163) |

### Instruction counts of the rows whose code changed

`nts-bench --count` on the 35 rows above, the candidate's `nts-bench`
(`2d6b1c031c0b65e24632ee6ee805e0455b4a54d7e9db98b95588bfe84d59b067`) against
main's (`412258744817c6195479a5c802700bb5530f87ca5b72c9da8d532dace5285e72`),
on CPU 0 with no lock; the native band is 1 basis point
(`count/cand.out` `0fac806aaa200d4b3e26db3f344f963696d0bb840a9a77195e20030604806fae`,
`count/base.out` `d052dac0d1777906695f5838daf3782fd0a8a679d4ca643d757eb65c1c1d61e4`):

| Row | C main | C candidate | C ratio | LLVM main | LLVM candidate | LLVM ratio | Verdict |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| fib | 6356233 | 6674040 | 1.0500 | 6356231 | 6674040 | 1.0500 | higher, as in round 1 |
| awfy-permute | 280848 | 295328 | 1.0516 | 275808 | 293908 | 1.0656 | higher, as in round 1 |
| tree-teardown | 597435 | 626011 | 1.0478 | 597436 | 626012 | 1.0478 | higher, as in round 1 |
| awfy-list | 284079 | 287690 | 1.0127 | 284079 | 287690 | 1.0127 | higher, as in round 1 |
| awfy-towers | 718945 | 727135 | 1.0114 | 645095 | 653285 | 1.0127 | higher; the same 8190 instructions as round 1 over main's newer base |
| awfy-queens | 266553 | 268793 | 1.0084 | 266548 | 268788 | 1.0084 | higher, as in round 1 |
| clbg-binary-trees | 53447178 | 53770784 | 1.0061 | 53447173 | 53770768 | 1.0061 | higher, as in round 1 |
| awfy-nbody | 134750924 | 134750925 | 1.0000 | 142000929 | 142000928 | 1.0000 | within the band (class-only) |
| generator-dispatched | 2073064 | 2073064 | 1.0000 | 2073065 | 2073065 | 1.0000 | equal (class-only) |
| upcast | 113713 | 113713 | 1.0000 | 113708 | 113708 | 1.0000 | equal (class-only) |
| printer-erased | 282804 | 282804 | 1.0000 | 274615 | 274615 | 1.0000 | equal |

Every ratio is round 1's, so its node standings and "no flip" verdicts above
hold. The other rows have no native count on either compiler: the JetStream,
ARES-6 and Octane rows and awfy-cd and awfy-havlak count node and Bun only;
awfy-json and octane-navier-stokes fail clang on main as well,
jetstream-ai-astar times out building on both, awfy-storage's counted run
aborts on both, event-loop-timers counts no native column, jetstream-offline-
assembler refuses on both, and the three `rss-clbg-binary-trees-*` rows are
launch rows timed under the lock.

## Fourth review: a raising interface accessor entry

The review of `cdb811a555` found a recursion through an interface getter or
setter ended the process where node throws to the caller's `catch`. The
raising entry an interface's dispatch calls
(`Face#get x@interface<N>@<owner>@raises`, `lower::access_family_functions`)
calls its raising accessor and returns its result, but was built not raising,
so the stack check placed in it found no raise route and took `Route::Exit`.
A function's `raises` is preserved by its adapters; this entry now raises
whenever its target does. Present since round 1.

A throwaway audit (an instrument in `stack_checks::prepare`, never
committed) listed every call to a raising callee that no `nts_raising` test
follows in a body that does not raise, prepared for C, over the census's
projects, every benchmark row and the probes, after the fix. It found no
generated forwarder (interface adapters, parameter entries, uniform entries).
Its one row is a direct call of a raising `toString` in a string
concatenation inside jetstream-wsl's `makeEnum`, which preparation then
refuses for another reason; it is outside the stack checks
(`~/.cache/nts-scratch/885/round3/audit/rows.tsv`, `729bf8200e0226c4001cc20cce677b28fab9e4843c6925f7fde790db0bca5193`).

### Checks at `2144fc023c`

The compiler (`nts`
`0156509bdeca4410fdcffff787027ca0080e22766f31ce0e452a5388bae923d6`), evidence in
`~/.cache/nts-scratch/885/round3/round4/`:

| Check | Result | Evidence |
| --- | --- | --- |
| `a-recursion-through-an-interface-accessor-is-caught-as-node-catches-it`, its `-llvm` twin and its `-control`, C and LLVM against node | Candidate: all three equal to node. Round 3 (`a6b63e7336`): the guard and its twin exit 1 with "nts: uncaught RangeError", the control agrees. Main: all three stop with status 134 | `fixtures/summary.tsv` (`5a40d6945560a04d2fa8083108c84d7d2016e5ef88177c0031089939dab67d87`) |
| `inner.ts --no-agree` | fmt, clang-format, clippy, build, tests (696 s) all PASS | `inner/inner.log` (`1bc6847ec9641bb6f42282575513a52ce15d485dfd22f7eadf53a9132c16cf77`) |
| test262 records | 7017, 895, 9, 55, 17; 0 regressed, changed or missing; reconciled | `t262/language.out` (`e429f1917d01db2ba094f8072a10a5d91c7f25dfbe85f9829282c397c5117349`), `builtins.out` (`7cd959158f9515676595c256bdb3054f2802a55a7cb64904cf98912aa68fa2c2`), `annexb.out` (`d9ed86268d97c8ead580529ba5add2bf8537eaa671178febc50831b6f79627b2`), `staging.out` (`c2b762fb1c7d49310507ebd63e273e5d963041e0cbcd1af3b768e75631cf1447`), `harness.out` (`3e5b6209510b208c4b2f9b69e3c97a926ba1c76882a66b419c9a183bf8253302`) |
| The invariant census | 0 defects, 0 panics on C, LLVM and the JVM; the class laid out in 126 programs (the three new fixtures among them), 273 making their own, 1404 neither | `census/rows.tsv` (`bb19d7a5e2f24fb6b05175f00041583499a33dbdfc1ab47e389b6e6dc80f678e`) |
| Emitted code against round 3 (`a6b63e7336`), every row (`emit-compare4.sh`) | 185 rows byte-identical in C and LLVM; jetstream-offline-assembler refuses on both for its own `Ctor_*` bases; jetstream-lebab-wtb skipped (#1163). No benchmark row has an interface accessor entry that raises, so round 3's counts stand | `emit/summary.tsv` (`037983ec4f08b25fcddc5c04340701ec3f9d93423e98162243a3dbe79087ce6f`) |

## Decisions

| Decision | Chosen | Instead of | Why |
| --- | --- | --- | --- |
| Where to check | Before each call that can close a cycle in the prepared program | Every function entry; lowering's symbol graph | A non-recursive row pays nothing. Lowering's graph has no node for an unnamed callback, so a recursion through `sort` missed its check. |
| Closure call targets | That class's bodies when the receiver holds only one closure class (`fields::called_closure_classes`), in both readings | The whole slot | Read as the whole slot, every closure of one signature shared a cycle (module-closures 5.5×). |
| A check nothing catches | One returning call, `nts_stack_check_or_exit` | A check followed by a stop | A block that ends the process left shrink-wrapping no restore point (fib +35%). |
| The check and ownership | `READS_THE_STACK` stores nothing | A call that may store | A borrow such as `tree.left` survives the check (tree-teardown +27%). |
| A check inside a call region | Only the stack-overflow error is detached from the region (`nts_region_detach`, emitted by stack checks alone) | Treating the raise as an escape that gives up the region | clbg-binary-trees keeps its tree in one region; the test `regions::only_the_stack_overflow_error_is_detached_past_a_region` holds the rule. |
| The limit | The stack's end plus 256 KiB of headroom, per thread | A guard page and a fault handler | A fault handler cannot start a catchable raise. |
| Where the thrown `RangeError` is laid out | In lowering, through `provided_class`, in a program whose calls can close a cycle on a widened reading of the lowered program (`stack_checks::can_overflow`); preparation stops as a compiler defect on a cycle it lacks | In every program (round 2); by the stack checks in preparation (round 1) | Every class decision lowering makes must see the class; in every program it cost every program a printer and every JVM program a class. |
| An addon's thread-local model | The default (`__tls_get_addr`), a change from the approval | `initial-exec`, as approved | `initial-exec` puts a library's whole TLS block in glibc's static surplus: a C host failed its fourth load, node loaded sixty. Whether addons take it is #1174. |
| Which bodies wait | 2a/2c elision as a held task; C runtime helpers that recurse (2d) as its own task | Both in this change | Each needs its own proofs and wrong-accept fixtures. |
