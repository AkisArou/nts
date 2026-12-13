# Map and JSON benchmark comparisons from 2026-11-27

[#1105](https://github.com/AkisArou/nts/issues/1105) follows 58 benchmark
cells in 16 cases. The original population is
`~/.cache/nts-scratch/coordinator/nightly-20261127/slower.tsv` (SHA-256
`ede9b78ecee45ac6a7d0dd5e2dc45e481ad56b5181204770086763fced5d65c9`).
The table at `90f0e2f624` identifies the best run for each cell in the
[2026-11-27 run](../../results/benchmarks/runs/2026-11-27-0cd07c4baf18-fd2c4e9c08e84cdb8985aee8fc3a0141.json).
The current standing comes from the table at `f8cbf2f39f64`, rendered from
the [2026-12-10 run](../../results/benchmarks/runs/2026-12-10-797b0cffee08-84d2a960ce6846898217490d56e4dfe3.json).

The current report puts 44 cells inside their ratio allowance. Thirteen
show a ratio loss with backend time inside its allowance. One, `json-serialize`
on C against ScriptC, also exceeds its backend time allowance. The older
report allowed comparisons across different comparator builds. Of the 58
original cells, 28 used a different node or Bun build at their own best.
Every comparator in the original list had a lower measured time on 11-27
than at the cell's own best. For example, on `map-and-set`, C took
4,609.87 ns at its best and 4,606.47 ns on 11-27. Node went from 9,477.27 ns
on v24.20.0 to 7,110.88 ns on v26.13.0. On `json-stringify-typed`, Bun JIT
kept the same build and went from 1,711,776.50 ns to 777,928.35 ns, while C
went from 388,802.63 ns to 343,243.11 ns.

The 11-16 investigation covers `map-word-counts` on all three backends and
`map-and-set` on JVM. All eight of those cells in the 11-27 list are within
their ratio allowances on 12-10. The 11-24 investigation has no case
in common with this list. [#805](https://github.com/AkisArou/nts/issues/805),
[#1059](https://github.com/AkisArou/nts/issues/1059)

The joined raw times, comparator identities and ratios for both sittings
are in `~/.cache/nts-scratch/1105/cell-history.json` (SHA-256
`d87b725feae880a345c3b297804d3401e812cbf311f065bfe6dc1d83f7502349`).
