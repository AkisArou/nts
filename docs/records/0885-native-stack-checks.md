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
| `tests/programs/a-stack-overflow-is-a-catchable-range-error`, candidate | C and LLVM stdout equal to node's, exit 0 | `slice2/fixture/cand-proj/.probe/{node,c,llvm}.out` (all `0b942e30787e409242ffb0fadfdf19ccda6880031ec101b06318578457e74096`) |
| The same fixture on main | C and LLVM abort with status 134, `nts: refused: the call stack is exhausted` | `slice2/fixture/base-proj/.probe/c.err` (`ae8d5455487550537db679fe5d1616475e660c00bdf2a93e6321f95bc9851ce9`) |

Scratch paths are under `~/.cache/nts-scratch/885/`.

The fixture's cases include a recursion through an implicit `toString`, a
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

## Decisions

| Decision | Chosen | Instead of | Why |
| --- | --- | --- | --- |
| Where to check | Before each call that can close a cycle in the prepared program | Every function entry; lowering's symbol graph | A non-recursive row pays nothing. Lowering's graph has no node for an unnamed callback, so a recursion through `sort` missed its check. |
| Closure call targets | The resolved closure when the receiver holds only one | The whole slot | Read as the whole slot, every closure of one signature shared a cycle (module-closures 5.5×). |
| A check nothing catches | One returning call, `nts_stack_check_or_exit` | A check followed by a stop | A block that ends the process left shrink-wrapping no restore point (fib +35%). |
| The check and ownership | `READS_THE_STACK` stores nothing | A call that may store | A borrow such as `tree.left` survives the check (tree-teardown +27%). |
| A check inside a call region | Only the stack-overflow error is detached from the region (`nts_region_detach`, emitted by stack checks alone) | Treating the raise as an escape that gives up the region | clbg-binary-trees keeps its tree in one region; the test `regions::only_the_stack_overflow_error_is_detached_past_a_region` holds the rule. |
| The limit | The stack's end plus 256 KiB of headroom, per thread | A guard page and a fault handler | A fault handler cannot start a catchable raise. |
| Which bodies wait | 2a/2c elision as a held task; C runtime helpers that recurse (2d) as its own task | Both in this change | Each needs its own proofs and wrong-accept fixtures. |
