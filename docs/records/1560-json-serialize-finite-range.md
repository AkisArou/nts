# JSON serialization’s finite-range index count

The C instruction increase is absent on verified
`0350bfdc8566c599cecad86faa870c16d0ca03a1`, which includes the #1558 fix.
For `work(1e0)`, the direct and checked C relinks both have a median of
**131,820.02 instructions per call** over three paired replays. The six
observations span 0.24 instructions per call, inside the 0.01% band. Both
arms match Node’s checksum `40b1fe0000000000`. Verified’s generated C still
uses the unchecked load proved by #966, whose finite and non-finite range
guard passed. [#1560](https://github.com/AkisArou/nts/issues/1560)
[#966](https://github.com/AkisArou/nts/issues/966)

The ordinary verified benchmark build counted 131,820.01 on C and
131,813.05 on LLVM. The C count is 5.99% below the historical own best of
140,213.01 at `fded76fbd420c5ade20f54450dc53808431b8585`.
[November own-best comparison](benchmarks-20261127-slower-rows.md#json-serialize-c-instruction-regression)

## What changed at the historical boundary

Each native count uses 4,000 calls after 4,000 warm-up calls on CPU 0, with
the equally warmed empty bracket subtracted. The two adjacent pins and
verified use byte-identical workload sources and generated C++ drivers.
The historical and verified relinks each use the runtime and driver objects
of the pin whose generated C was edited. Every count and the accepted Node
oracles returned `40b1fe0000000000`.

| Historical arm | C instructions per call | LLVM instructions per call |
| --- | ---: | ---: |
| Parent `a4a9095da8f76978564a2dc9542cf608d864ed63` | 140,064.72 | 140,235.96 |
| Finite-range proof `13a64688c471dd9bd347071a27a1aa613f2a006b` | 140,348.78 | 140,350.06 |
| Finite-range pin with the one checked C load restored | 140,064.95 | |

The C control restores `nts_index` at the single changed load. This makes its
generated C byte-identical to the parent’s, and its count falls by 283.83
instructions per call. LLVM changes the corresponding call to `fptoui`.

ThinLTO inlined the integer-specialized clone into the public `work` in
both historical builds. The `1e0` input takes that clone. The direct load
in the generic arm, at `work+0x3df3` in the changed C binary, has zero
executions in the instruction trace. The generic-arm change perturbed
Clang’s register allocation in the taken clone, adding stack spills and
reloads. Subtracting the warmed empty Callgrind trace puts the entire
historical difference in `work` on both backends. Its own C instructions
rose from 33,405 to 33,689 per call, and its own LLVM instructions rose from
33,576 to 33,690.

| Executed C instructions in `work` | Change per call |
| --- | ---: |
| Stack `mov` | +416 |
| Other `mov` | −114 |
| Address calculation (`lea`) | −15 |
| Integer addition (`add`) | −1 |
| Alignment padding | −2 |
| **Total** | **+284** |

## Toolchain and receipts

Each `nts-bench` links the nts compiler from the listed revision. A
checked relink inherits the compiler identity of the direct arm.

| Arm | nts revision | `nts-bench` SHA-256 |
| --- | --- | --- |
| Historical parent | `a4a9095da8f7` | `bf56d376a9035c82ab38005799b35345d4d3b35d9a1a7bdd1ae6654064274217` |
| Historical proof and checked relink | `13a64688c471` | `39cda1042ae5576aa7a50b0f47858b08163062ab3886f1f1076d0fd2411f7886` |
| Verified direct and checked | `0350bfdc8566` | `44145b7bf1b159891738a2d793a1799d39b443c8990c64d92975ac951d3f5050` |

Verified’s companion sealed `nts` has SHA-256
`6a06e1c681986dfe9991ad6e5a7081c28800c6ef37a0fdc4a6aee8d3dbe3d15a`.
All arms use Clang 23.1.5 for x86-64, SHA-256
`ff89ab5fa1c49c203cd4eb4fd61acab7672fd34cd8d33762542c1e1218b4f298`,
with `-O2 -flto=thin -march=x86-64-v3 -falign-loops=32`. The Node
oracle uses Node 26.13.0.

`~/.cache/nts-scratch/1560/artifact-sha256.txt` indexes the fixed-work
receipts, raw perf brackets, binaries, generated sources, accepted Node
observations and raw instruction traces. Its SHA-256 is
`7a7ebd898c1326c066018b471be9ad0a31e7ca00afc4d906233fea01b2087c28`.
The verified pairs are under `controls.cPa8dM/verified-{direct,checked}-{1,2,3}/`
relative to that scratch directory. The instruction-address comparison is
`trace/nts-work-delta.txt`, SHA-256
`d7521ad2d19010316496ddfb74be61606b0374be884c592b657bf726862e1594`.
The manifest also binds the passing verified core `tests` verdict and the
focused `native_scalars::loop_index_remainders_fit_c_int_only_with_finite_whole_dividends`
test receipt.
