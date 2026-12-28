# Native table index comparison

#1702 compared table layouts at parent `81651a5f5709585a5fe1d6a3b75801844912d2c1`.
Each layout used the same C and LLVM benchmark harnesses, repetitions and 40
process keys. The fixed #1701 key was a separate control. Counts subtracted
the benchmark driver's empty windows. The instrumented binaries separately
recorded probe work and table block allocations. All checksums agreed with
the exact-parent harnesses.

The measured parent held at most half its index slots occupied. On
`map-word-counts`, 64 of 96 vocabulary terms were inserted. Its table used
64 entry positions and 128 index slots. It spent 1,436–2,275 scalar probe
steps per operation and compared 855 keys per operation across all seeds.
The selected layout spent 1,121–1,246 probe steps and the same 855 key
comparisons. Its longest lookup in this row fell from 22 probes to 5.

| Row | C spread | LLVM spread | C mean vs pre-#1524 | LLVM mean vs pre-#1524 | Parent table allocation bytes/op | Selected layout bytes/op |
|---|---:|---:|---:|---:|---:|---:|
| clbg-k-nucleotide | 0.251% | 0.274% | −12.679% | −12.846% | 2,162,784 | 2,162,784 |
| map-and-set | 1.384% | 1.377% | −8.202% | −8.164% | 36,288 | 36,288 |
| map-entries-top-k | 0.375% | 0.373% | −3.823% | −4.663% | 22,176 | 22,176 |
| map-literal-keys | 0.001% | 0.001% | −8.676% | −8.676% | 352 | 352 |
| map-word-counts | 1.582% | 1.559% | −8.196% | −7.558% | 5,280 | 5,280 |
| record-word-counts | 1.193% | 1.195% | −5.440% | −6.377% | 6,240 | 6,240 |
| str-map-keys | 1.325% | 1.314% | −11.909% | −12.201% | 5,280 | 5,280 |

Spread is maximum divided by minimum, less one. Table bytes sum the
key, value, hash and index blocks allocated per operation, including
replacements during growth. Both backends observed the same table bytes.
The pre-#1524 mean reference is the archived native count snapshot
`9f7b8183920d6c03cfb794b65dc34496970a7727`. The longest lookup in the
selected cohort was eight scalar probes on `clbg-k-nucleotide`.

Robin Hood read displacement on each occupied slot. It met the spread
target in four of fourteen cells and the mean target in two. Eight- and
sixteen-slot SIMD groups met the spread target in every cell and the mean
target in two. A quarter-loaded full-width index met the mean in twelve
cells and doubled its index bytes. The equal-byte packed quarter-load
index with the tiny hash scan missed the spread target in six cells and
the mean in both `map-and-set` cells.

The raw decision tables are in kept issue scratch.

| Table | SHA-256 |
|---|---|
| `~/.cache/nts-scratch/1702/forty-keys.tsv` | `28b394112b883c1000f9bd6b97bd73280b3622fdc5402af8597f04b47189eca2` |
| `~/.cache/nts-scratch/1702/refined-forty-keys.tsv` | `e5fa2954ec07129eedb700e092f164649c9e380a2e2bca87676c138ba1ac64b7` |
| `~/.cache/nts-scratch/1702/sparse-forty-keys.tsv` | `402e44031fe344b3ed1e62b22d9b8817075dbfad3663379c975c412987075fb9` |

## Production requirements measured separately

The exact parent, the untouched winner, and successive scratch builds used
the same driver, repetitions, emitted programs and fixed count key. Values
are percentage changes in instructions per operation against the exact
parent. The portable narrow winner uses two SSE2 vectors for the tiny read.
The wide build dispatches to a separate probe loop, and the next step
continues from the first reusable slot only after an insert sees a
tombstone. The final step removes the index read from a current entry token.

| Row | Lane | Portable narrow | Add wide IDs | Reuse after first tombstone | Pass entry ID on hit |
|---|---|---:|---:|---:|---:|
| clbg-k-nucleotide | C | −0.563% | +1.708% | +0.753% | −6.920% |
| clbg-k-nucleotide | LLVM | −0.698% | +1.112% | +0.594% | −6.781% |
| map-and-set | C | −9.971% | −0.814% | −3.859% | −3.859% |
| map-and-set | LLVM | −9.926% | −0.815% | −3.846% | −3.846% |
| map-entries-top-k | C | −3.655% | +4.939% | +4.300% | −4.086% |
| map-entries-top-k | LLVM | −4.003% | +4.085% | +4.420% | −3.836% |
| map-literal-keys | C | −5.252% | −3.143% | −3.145% | −3.145% |
| map-literal-keys | LLVM | −5.253% | −3.144% | −3.147% | −3.147% |
| map-word-counts | C | −9.435% | +3.885% | +3.622% | −7.748% |
| map-word-counts | LLVM | −9.461% | +2.485% | +3.649% | −7.493% |
| record-word-counts | C | −5.677% | +1.408% | +4.182% | −5.624% |
| record-word-counts | LLVM | −6.479% | +1.296% | +3.661% | −5.641% |
| str-map-keys | C | −8.060% | −2.009% | −2.182% | −5.943% |
| str-map-keys | LLVM | −8.274% | −2.143% | −2.314% | −5.739% |

The full step table is `~/.cache/nts-scratch/1702/winner-step-table.tsv`,
SHA-256 `4658a115b1aed2327e3cc09ead4b8340163171a4083056d9a6e7ecf0eddbaf9b`.

## Production measurements before the ThinLTO fix

The production runtime at `150d79af6a02c86bfb801115de50a8bd882e7def`
passed the 40-key cohort against the same parent and archived pre-#1524
reference. All 574 candidate checksums matched the exact parent. The
longest lookup on map-word-counts fell from 22 probes to 5. The C and LLVM
rows allocated the same table storage as the parent across all keys.

| Row | C spread | LLVM spread | C mean vs pre-#1524 | LLVM mean vs pre-#1524 | Table bytes/op before and after |
|---|---:|---:|---:|---:|---:|
| clbg-k-nucleotide | 0.268% | 0.269% | −18.472% | −18.400% | 2,162,784 |
| map-and-set | 1.313% | 1.306% | −3.398% | −3.387% | 36,288 |
| map-entries-top-k | 0.348% | 0.345% | −4.434% | −4.374% | 22,176 |
| map-literal-keys | 0.001% | 0.001% | −1.079% | −1.079% | 352 |
| map-word-counts | 1.498% | 1.472% | −6.664% | −5.723% | 5,280 |
| record-word-counts | 1.150% | 1.143% | −5.538% | −5.681% | 6,240 |
| str-map-keys | 1.272% | 1.256% | −10.319% | −10.207% | 5,280 |

The exact LLVM RSS launches exposed a preexisting difference in the CLI
link recipe. The runtime object was compiled for the selected CPU. The
LLVM program bitcode omitted CPU attributes and the CLI link defaulted
to baseline x86-64, which left the runtime entry calls out of line.
The C program already carried CPU attributes. Relinking the same LLVM
objects for the selected CPU made the runtime calls inline on both commits.
The three LLVM launches then took 6.113%, 4.513% and 3.822% fewer
instructions at 8,192, 16,384 and 32,768 respectively. The link change
belongs to [#1837](https://github.com/AkisArou/nts/issues/1837).

| Table | SHA-256 |
|---|---|
| `~/.cache/nts-scratch/1702/forty-keys-150d79.tsv` | `642bb93443a40422eb8e23cf6194067e6d63d6a8bd516e16068f5ce34cdeb58c` |
| `~/.cache/nts-scratch/1702/table-bytes-150d79.tsv` | `c095615260ab694045b0dab6df31c8e3361a40b507168b25c5ba2f48cb4d2007` |
| `~/.cache/nts-scratch/1702/rss-comparison-150d79.tsv` | `3f4f93cb003a0c84c8c8d1dc32f968b63a5bbf00e2d8c5110c8ff02b8b291e30` |
| `~/.cache/nts-scratch/1702/rss-equivalent-links-150d79.tsv` | `92caded01ab978377b001a457b436c45cf00ba89c441a722de62074f2e8d74c9` |
