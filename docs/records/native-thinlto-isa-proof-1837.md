# Native ThinLTO ISA proof for #1837

The launch control compares the parent at
`5de11c0addfc60ca2bf30e14e7bd8bf35a37ca18` with the selected ISA forwarded
to the link. Each CPU sample includes Clang and its waited descendants.
The table gives medians of seven interleaved relinks on CPU 16 using the
same objects. Direct runtime call sites are counted from calls to `nts_*`
in the pre-link LLVM program bitcode.

| Row | Program bitcode bytes | Default CPU s | Selected CPU s | Extra CPU s | Runtime call sites | Extra CPU µs per site |
|---|---:|---:|---:|---:|---:|---:|
| growth-grown | 5,044 | 0.499608 | 0.510681 | 0.011073 | 6 | 1,845.500 |
| rss-clbg-k-nucleotide-8192 | 45,564 | 2.713042 | 3.019749 | 0.306707 | 167 | 1,836.569 |
| rss-clbg-k-nucleotide-16384 | 45,568 | 2.234552 | 2.547535 | 0.312983 | 167 | 1,874.150 |
| rss-clbg-k-nucleotide-32768 | 45,564 | 3.169372 | 3.603345 | 0.433973 | 167 | 2,598.641 |
| clbg-k-nucleotide | 45,904 | 1.327464 | 1.674192 | 0.346728 | 162 | 2,140.296 |

The extra CPU per call site spans 1.42× as the call count rises from 6 to
167. The three RSS sizes exercise the same static call sites under
different launch inputs. The measured scaling is consistent with a
linear cost in runtime-helper call sites. On the longest LLVM benchmark
link, `clbg-k-nucleotide`, the selected LLVM link was within 2% of the
selected C link. The actual benchmark uses the selected ISA in both
revisions. Its paired candidate-to-parent LLVM link ratios were 0.991×
for `clbg-k-nucleotide` and 0.997× for `growth-grown`.

| Row | Default LLVM CPU s | Selected LLVM CPU s | Selected / default | Selected C CPU s |
|---|---:|---:|---:|---:|
| rss-clbg-k-nucleotide-8192 | 2.713042 | 3.019749 | 1.113049 | 3.333737 |
| rss-clbg-k-nucleotide-16384 | 2.234552 | 2.547535 | 1.140065 | 2.442183 |
| rss-clbg-k-nucleotide-32768 | 3.169372 | 3.603345 | 1.136927 | 2.621690 |
| clbg-k-nucleotide | 1.327464 | 1.674192 | 1.261196 | 1.642088 |

The CLI candidate forwards the ISA on the actual link argv. On all three
RSS launches, `baseCounts` inlines the entry, get and set substring map
helpers. All six default C and LLVM runs matched their Node checksums.
QEMU `qemu64` reproduced the Node output for both baseline backends on
the three RSS workloads and the portable test program. Objdump found
zero VEX or EVEX encodings in those eight binaries.

| RSS input | C parent instructions | C selected instructions | LLVM parent instructions | LLVM selected instructions | LLVM change |
|---|---:|---:|---:|---:|---:|
| 8,192 | 121,542,412 | 121,542,390 | 156,566,136 | 121,607,335 | −22.33% |
| 16,384 | 241,683,587 | 241,683,580 | 311,665,605 | 241,813,372 | −22.41% |
| 32,768 | 471,236,491 | 471,236,481 | 610,615,438 | 471,495,941 | −22.78% |

All three C executables were byte-for-byte identical between the parent
and candidate. Clang already attaches their CPU and feature attributes
to the C program's functions. All 260 comparable benchmark count cells
were within their 1 bp bands. The benchmark command already forwarded
the selected ISA at link time.

## Historical same-object link controls

The #1702 diagnostic retained the LLVM default and selected link pairs
at `81651a5f5709585a5fe1d6a3b75801844912d2c1`. Its LLVM counts are
medians of three launches per link. For C, the driver recipe captured on
the largest launch was replayed on each size's original objects and
libuv archive. Adding `-march=x86-64-v3` was the only argv change.
For each size both C link outputs were byte-for-byte identical to the
recorded original executable. Both replay outputs also matched a fresh
Node run. The C column gives the retained five-launch median for the
common executable. The quiet-CPU check timed out twice before a fresh
recount could start.

| RSS input | LLVM default instructions | LLVM selected instructions | C instructions for either link | Node checksum |
|---|---:|---:|---:|---:|
| 8,192 | 156,573,106 | 121,614,300 | 121,542,404 | 2061657266 |
| 16,384 | 311,672,587 | 241,820,330 | 241,683,576 | 2086164041 |
| 32,768 | 610,622,345 | 471,502,912 | 471,236,476 | 1188696770 |

| Historical evidence | SHA-256 |
|---|---|
| `~/.cache/nts-scratch/1702/rss-smaller-controls-150d79.log` | `93ad9807ef75d2b2465b9470155ba10f136c07b885b5d030f1acd2339af4a6cd` |
| `~/.cache/nts-scratch/1702/rss-link-perf-150d79.log` | `0a3bbd27940ce1084e6737b8ab95ac65324907cf59dcdcfcb0d37d70d833fedc` |
| `~/.cache/nts-scratch/1837/historical-c-81651/receipts.sha256` | `f621e5e5aebf938a7bec8f4906c91fbca07f940c1e0a9c215e075f4eebe91a49` |

## Submitted revision receipts

The receipts are under `~/.cache/nts-scratch/1837`.

| Evidence | SHA-256 |
|---|---|
| `link-cpu-per-callsite.tsv` | `b22be74a8ab28e67fb9f40e1664ef8330e93564d4c381866c3f6b8ec1db628cf` |
| `link-cpu-callsite-inventory.json` | `fed2dcbb1e9c7ba45b79867663a06430292b53b8784a0160a05d3966ae331a08` |
| `bench-link-scale.tsv` | `714e9829d00682506fbe6bb64f8521cf970d2e25b06c39fb052822e069aae516` |
| `launch-link-cpu.tsv` | `461d716accd09eb36e086f319048f49236079c7cb8e5d392140687c8271bec47` |
| `launch-counts.tsv` | `5c3e0fbf5a238e0fb8f28f5a3d0cbaa7e950e2416293f942d1c1e3e254dd31bc` |
| `launch-baseline.tsv` | `9ed47f1a0db4620cf2d9b9719f2476dd4bd836ffa2f39358b6f21fe7f42e283c` |
| `baseCounts-calls.json` | `cb6d154159129162e48cd782e8c9e654db0776106c8d51660805fea111e3dfbc` |
| `benchmark-comparison/counts.tsv` | `6dea49b50f95104035c7ee3eab8acb3fdb828c8caabc1ae6e7655c958a62cf6f` |

See the [decisions log](notebooks/decisions-log.md#one-isa-selection-for-native-thinlto-12-28).
