# size-json executable growth and packed ELF relocations (#1582)

The December 14 nightly flagged both stripped native products against the
November 29 best. ScriptC held at 408,320 stripped bytes. The two clean
endpoint pins reproduced the nightly shipped sizes and stripped SHA-256s
with clang and llvm-strip 23.1.5. Every historical product and its stripped
copy agreed with Node. The strip SHA-256 was
`fad8cfd6c0ce26273914d343facb65e1bbd7cace739ad9c85f2e62055f3ded59`.
[November 29 run](../../results/benchmarks/runs/2026-11-29-927c10eec4d8-731fc00b681642ce884d6d1388e845de.json)
[December 14 run](../../results/benchmarks/runs/2026-12-14-ab4736a5985a-009906f1ad894fb0b334e53115aafd18.json)

## Historical builds

All sizes are file bytes. Both C and LLVM gained 20,480 stripped bytes between
the endpoint pins. The respective ceilings at 1.05 times the best are
304,609 and 291,706 bytes.

| Pinned compiler | C shipped | C stripped | LLVM shipped | LLVM stripped |
|---|---:|---:|---:|---:|
| `927c10eec4d8` November 29 best | 697,992 | 290,104 | 686,688 | 277,816 |
| `00bdfbdd3f25` before the string-layout landing | 698,216 | 290,104 | 686,912 | 277,816 |
| `64f0f77cd99d` parent of the string-layout landing | 698,216 | 290,104 | 686,912 | 277,816 |
| `9760f2915335` always-valid string data pointer | 714,784 | 306,488 | 703,480 | 294,200 |
| `ea2bf6bb115e` prior to exact concatenation | 714,656 | 306,488 | 703,344 | 294,200 |
| `8ab36810aa86` exact concatenation | 710,640 | 302,392 | 703,344 | 294,200 |
| `c0a24268e28c` fold finite chains | 710,640 | 302,392 | 703,344 | 294,200 |
| `8542a897e08c` preserve concat execution frequency and destinations | 714,696 | 306,488 | 703,304 | 294,200 |
| `6782e323b5fd` before the final number-writer changes | 714,760 | 306,488 | 703,504 | 294,200 |
| `a0971a4b24b7` last number-writer change | 718,856 | 310,584 | 707,600 | 298,296 |
| `ab4736a5985a` December 14 endpoint | 718,824 | 310,584 | 707,560 | 298,296 |

The major step was `9760f2915335` (#1129). Its parent and child differ by
16,384 stripped bytes and 16,568 shipped bytes on each backend. The native
string layout added a directly readable data pointer to every string.
The 256 static one-unit strings each gained one eight-byte field and one
24-byte relative relocation entry. They account for 2,048 data bytes
and 6,144 of the new relocation bytes on each backend. String literals
also gained data-pointer relocations. The owned layout and one-load
string read are the approved string contract.
[Native string layout](../foundations/strings.md#stage-d-the-header-carries-what-the-hot-operations-ask)

| ELF section or named symbol in `9760f2915335` | C delta | LLVM delta |
|---|---:|---:|
| `.rela.dyn` | +6,912 | +7,200 |
| `.data.rel.ro` | +2,304 | +2,336 |
| `.text` | +6,528 | +6,784 |
| `nts_unit_strings` within `.data.rel.ro` | +2,048 | +2,048 |
| `nts_json_first_escape_at` | +1,812 | +1,812 |
| `nts_json_quote` | +1,802 | +1,802 |
| `nts_str_append_json_quoted` | +1,696 | +1,696 |
| `nts_str_replace_general` | +1,259 | +1,259 |
| `nts_json_write` symbol disappeared | −2,219 | −2,219 |

The rows for named symbols describe changes inside the sections. Symbol
sizes omit section padding and unnamed file data.

## Concatenation and decimal formatting

Replaying the historical runtime on the pinned emission reproduced the
stripped payloads of both control pins outside their build-id. The replay
uses the shipping reference-counting and file-offset defines and the same
objects, linker options and strip implementation. The early replay measures
the width-specialized join at `7724d61a2c9c`. Both late replay endpoints
have byte-identical emitted program and support sources outside
`nts_runtime.c`.

| Revision or isolated step | C stripped | LLVM stripped | Change |
|---|---:|---:|---|
| `c0a24268e28c` fold finite chains | 302,392 | 294,200 | Early control |
| `7724d61a2c9c` specialize join copy width | 302,392 | 294,200 | Same file sizes |
| `8542a897e08c` preserve concat execution frequency and existing destinations | 306,488 | 294,200 | C +4,096 |
| `6782e323b5fd` preserve captured destinations | 306,488 | 294,200 | Late control |
| `2b75998b9927` format numeric fragments in cold wrappers | 306,488 | 294,200 | Same file sizes |
| `268d0fcff2ae` count-driven digit writes | 306,488 | 294,200 | Same file sizes |
| `69c28d19b7f8` width-specialized digit fill | 306,488 | 294,200 | Same file sizes |
| `16fdf7cb003f` direct dispatch to trailing pairs | 306,488 | 294,200 | Same file sizes |
| `0e34aacc5fcf` inline the counted formatter | 310,584 | 298,296 | Both +4,096 |
| `a0971a4b24b7` bound binary64 exponent digit count | 310,584 | 298,296 | Same file sizes |

The `8542a897e08c` change restores the C bytes saved by exact
concat. Its C `.text` grows 2,688 bytes, including 2,669 in
`module__init`. LLVM's `.text` grows 1,376 bytes within the same ELF
file size. The subsequent counted formatter change forces `nts_u32toa`
into ordinary sinks. It adds 3,392 C text bytes and 2,368 LLVM text bytes.
`nts_number_format` adds 1,336 bytes in both products and the shared
407-byte `nts_u32toa` symbol disappears. C's `module__init` adds 2,144
bytes. LLVM's `nts_str_append_number` and `nts_number_to_string_into`
add 740 and 355 bytes. The two causes have independent follow-ups
[#1657](https://github.com/AkisArou/nts/issues/1657) and
[#1656](https://github.com/AkisArou/nts/issues/1656).

## Same-object relocation control

Relinking the December 14 products with the ordinary flags reproduced their
stripped SHA-256s. Adding GNU ld's `-z pack-relative-relocs` kept the pure
code size and moved the relative entries into `.relr.dyn`. Both versions
of each benchmark executable agreed with Node when run shipped and stripped.

| December 14 endpoint | Ordinary | Packed | Saved |
|---|---:|---:|---:|
| C shipped | 718,824 | 702,512 | 16,312 |
| C stripped | 310,584 | 294,280 | 16,304 |
| LLVM shipped | 707,560 | 691,256 | 16,304 |
| LLVM stripped | 298,296 | 281,992 | 16,304 |

There were 639 relative entries on C and 663 on LLVM. The corresponding
15,336 and 15,912 bytes left `.rela.dyn`. Its remaining eight entries
occupied 192 bytes in each product. `DT_RELRSZ` was 240 bytes on C
and 256 on LLVM. The packed products advertised `DT_RELR` and
`GLIBC_ABI_DT_RELR` alongside their existing `GLIBC_2.38` need.
[GNU ld](https://sourceware.org/binutils/docs/ld/Options.html)
[glibc 2.36 loader support](https://sourceware.org/pipermail/libc-alpha/2022-August/141193.html)

## Executable-size group

The initial linker change was built by `inner.ts` from
`refs/cited/1ce9ff12c5ebf44cca029fde975aa5b92bbd7d82`. The
`proof-binary.json` and `final-source-proof.json` receipts identify the
same compiler source digest and binary SHA-256 for that build and the
initial submission `9931338aa27a87934d703e28fd07e2c7f3b7f73c`.
The paired builds use the benchmark's `app.cli()` recipe and one strip
binary. A scratch GNU ld trace times the real linker. For the ordinary
control it removes the packing flag. For the packed measurement it
passes the same linker arguments through. A direct, untraced `size-json`
build in each lane reproduced the shipped and stripped files byte for byte.
All executables that built agreed with Node on glibc 2.44, in both views.
The ScriptC reference is the December 14 nightly's pinned comparator.

| Row | Lane | View | Ordinary bytes | Packed bytes | ScriptC bytes | NTS / ScriptC, ordinary → packed |
|---|---|---|---:|---:|---:|---:|
| `size-hello` | C | Shipped | 506,920 | 506,992 | 66,536 | 7.61873 → 7.61981 |
| `size-hello` | C | Stripped | 105,696 | 105,768 | 53,224 | 1.98587 → 1.98722 |
| `size-hello` | LLVM | Shipped | 506,920 | 506,992 | 66,536 | 7.61873 → 7.61981 |
| `size-hello` | LLVM | Stripped | 105,696 | 105,768 | 53,224 | 1.98587 → 1.98722 |
| `size-json` | C | Shipped | 719,016 | 702,704 | 464,872 | 1.54670 → 1.51161 |
| `size-json` | C | Stripped | 310,584 | 294,280 | 408,320 | 0.76064 → 0.72071 |
| `size-json` | LLVM | Shipped | 707,920 | 691,608 | 464,872 | 1.52283 → 1.48774 |
| `size-json` | LLVM | Stripped | 298,296 | 281,992 | 408,320 | 0.73054 → 0.69062 |
| `size-flight-planner` | C | Both | Refused | Refused | Refused | — |
| `size-flight-planner` | LLVM | Both | Refused | Refused | Refused | — |

Stripped `size-json` is 1.01439× the C best and 1.01503× the LLVM best,
under the 1.05× allowance by 10,329 and 9,714 bytes respectively. Shipped
sizes are also within allowance. The hello control moves 72 bytes on both
lanes and views. Its 34 relative entries moved from 816 bytes of `.rela.dyn`
into 40 bytes of `.relr.dyn`. GNU ld retained the existing file alignment
and added dynamic tags, a version need and a section header. The flight
planner hit the existing `NTS1001` refusal for dynamic `new RegExp` before
the link on both backends. ScriptC refused it with `SC1090`.

The direct `size-json` links each removed the same 639 C and 663 LLVM
`R_X86_64_RELATIVE` entries as the same-object control. `llvm-readelf`
shows `DT_RELR`, `DT_RELRSZ` of 240 and 256 bytes and the hard
`GLIBC_ABI_DT_RELR` need, with the original hard `GLIBC_2.38` requirement for `__isoc23_sscanf` and
`__isoc23_strtol` referenced from the libuv archive. The ordinary binaries
and stripped copies were also inspected.

`nts-bench --count` ran for `startup-builtins`, `startup-empty`,
`startup-hello`, `size-hello`, `size-json` and `size-flight-planner`.
The runner returned `launch` for all six and emitted no instruction
counts. The ELF section and relocation counts above account for the
change in representation. Loader instruction cost was unmeasured.

## Link latency and fallback

Link wall time was recorded around GNU ld 2.47. Seven runs per mode and
backend alternated ordinary and packed flags on the same host, outside
CPUs 4–5. The median within-pair changes were −19.6 ms on C and +108.6 ms on LLVM.
The ranges overlap and the timings include contention on the shared machine. The measurement excludes compilation and the small ELF
read in the CLI.

| Backend | Link mode | Median ms | Observed range ms |
|---|---|---:|---:|
| C | Ordinary | 1,457.6 | 1,326.7–1,537.4 |
| C | Packed | 1,450.8 | 1,284.5–1,587.2 |
| C | Fallback ordinary link | 1,392.5 | 1,331.1–1,587.1 |
| C | Both fallback links | 2,862.2 | 2,675.4–3,004.7 |
| LLVM | Ordinary | 1,063.6 | 871.5–1,194.1 |
| LLVM | Packed | 1,170.3 | 1,019.7–1,284.5 |
| LLVM | Fallback ordinary link | 1,270.2 | 1,106.4–1,370.9 |
| LLVM | Both fallback links | 2,337.2 | 2,053.4–2,775.2 |

Five forced-fallback runs per lane substituted a real packed glibc 2.34
ELF for the first link output inside the private publication directory.
The CLI rejected it based on its hard version needs after excluding
`GLIBC_ABI_DT_RELR`, linked `size-json` in ordinary form, then published
that executable. It matched Node as shipped and stripped on every repeat. Each stripped
copy matched its ordinary control byte for byte and lacked both `DT_RELR`
and `GLIBC_ABI_DT_RELR`.
The size-group census observed zero fallbacks among its four linked
products. The explicit `Platform` deployment floor is tracked in
[#1655](https://github.com/AkisArou/nts/issues/1655) under #578.

The corpus census used each of the 1,297 top-level `tests/programs`
tsconfigs and their `src/main` entry to build C and LLVM `app.cli()`
products. It retained each project's settings and explicit fixture files.
Products were linked for the census and were left unrun.

| Corpus lane | Build attempts | Failed before link | Packed on first link | Ordinary fallback |
|---|---:|---:|---:|---:|
| C | 1,297 | 43 | 1,254 | 0 |
| LLVM | 1,297 | 43 | 1,254 | 0 |

Every successful corpus build had one packed linker invocation. The
observed fallback rate was 0 of 2,508 successful links on this host.

## Verification

The original three focused Rust tests cover a hard glibc need of 2.36 or later, a
lower or absent hard glibc floor, a linker rejecting the packing flag and
target selection. macOS, Windows, aarch64 Linux, musl and wasm enter the
original argument path. Shared and explicitly static products also keep
that path. `inner.ts --no-agree` passed the Rust runtime input audit,
formatting, Clippy, fresh compiler build and all 13 selected test harnesses.

The raw artifacts below are relative to `~/.cache/nts-scratch/1582/`.

| Artifact path | SHA-256 |
|---|---|
| `historical-products.tsv` | `7f1fad5f6bd6b24ec02e01023e9b20938dfe4a2e7bd9fc5017a67816f214d154` |
| `9760-symbol-delta.tsv` | `657e99dc33b953d1b1e20812b91a45194b0526ba2eea304c0ac886ed3020ae14` |
| `9760-relocations.tsv` | `3fcfab79e17160592fd6cf4b76e6c3ce1c5cbcd985057b3530af83cdda27c972` |
| `early-replay.log` | `c9eb1adba0c42b4e2dce23f057f0a7aa4869c7b64a97f91c172f74c632b571fb` |
| `8542-symbol-delta.tsv` | `2e88c2159214a9943321e188827115c46a2b03234156ee452f86ce287ae30743` |
| `late-replay.log` | `12263b47c06babd515434311cf194e413aa6b358ab030026a3fa967e704f69ec` |
| `0e34-symbol-delta.tsv` | `20960a2c7a5e4a1bbb21c641e26a6dfeaee569865924fc60cc6f221961fdb643` |
| `proof-binary.json` | `a0057135519c8a83a9ccd6df15e399a981453e34779a0edcfb9a8e8fe050f9e6` |
| `final-source-proof.json` | `3ec7f0680a97d33789adc60aac0accd99bdab223ef89ca3fa939f5589130c847` |
| `inner.log` | `2197e6f2fe6dbb1f683bf883ce0376cfe27344e809d1a91413f8845050db0ed8` |
| `inner-tests-summary.log` | `2062329f16e617bf83c038da4c8c9494037260128e767bd6c2066f58d5832e3a` |
| `launch-count.jsonl` | `85cb2ae3e8315301709666846bbf0359427bad7bff493e4f4c60f505902f1f2e` |
| `proof/low-floor/loader.txt` | `c5fa4d49c6639f50807adbb783389780954c72c6265d0e02dd55befec71a01b9` |
| `64f0f77cd99d/size-json/c/sections.txt` | `7d7198a7cef28c6f94cf9eb7ce7a78f03b1dd2347a59b33df45e4f184bb14186` |
| `9760f2915335/size-json/c/sections.txt` | `4ca17dca822de5295edfb8d4d9826ca331442ebde92cf7164ab427041dbff334` |
| `rela-ab4736a5985a/size-json/c/loader.txt` | `0f91407ec6ce4ce7c82123d37f9aef13b392f241092866af40c53522ea89484f` |
| `relr-ab4736a5985a/size-json/c/loader.txt` | `c94e53dd9024123922c121d210f8f470aa40ef03072c78c7427e67f3f7e62429` |
| `proof/size-json/c/size-json-c-ordinary.elf` | `b2d006ac44754e199e997e54e4661b8b08d5a692bb4ebf28ff4ee74e9988878e` |
| `proof/size-json/c/size-json-c-untraced.elf` | `6703ea36fed34c7e63e0306a8fa59818e7e7a4b6f654e209b37a550aa4f9796c` |
| `proof/size-json/c/size-json-c-untraced.stripped.elf` | `8f9889f85ad9ade9a53638a14e00c8a19726813d497b3dd8cd487e4d1066e038` |
| `64f0f77cd99d/size-json/llvm/sections.txt` | `122dde901c208f9001a4d154919ecbfce62971a9b3635fbcd13855cebd649337` |
| `9760f2915335/size-json/llvm/sections.txt` | `9be34eda9fa5c26cda8b5ead2e62bfaa295bb4eff7d22d81d333169b6a8b6559` |
| `rela-ab4736a5985a/size-json/llvm/loader.txt` | `250803d40df2ff7c804fe31343887a803c16ca2cf4eed5562003fcdbbaabd723` |
| `relr-ab4736a5985a/size-json/llvm/loader.txt` | `5bd05a3b83019f8cd9de61afa3e4cf2c29e59283fe153f04d61a1b41a0de4085` |
| `proof/size-json/llvm/size-json-llvm-ordinary.elf` | `5f4406903d9e7a1d64dff61be7a2bcc36d95f8ac8a7ee8ac7ac17b62eea96553` |
| `proof/size-json/llvm/size-json-llvm-untraced.elf` | `cebdefcd1f7e4beaec3b7586a0171757843ca7f3d8f75a7e3b2a4064228f3090` |
| `proof/size-json/llvm/size-json-llvm-untraced.stripped.elf` | `c51424fcc5e9d899a9851a3a598e98a4ee9d4b00fcfa591f8b41a03150db3146` |
| `proof.py` | `c13849e51120320bc64a1a3c1b0c4e731ee6cc06b880cd73bc9c40580b38a733` |
| `trace-tools/ld` | `a4a3b093b6bafb39468cfd6a8fbd2991b362d11d9772caf11e9ae980eb3bb850` |
| `summarize-proof.py` | `9b51d062bb07cc1a78073c68a14540fa3a3bd7f8fbaa944729389a201d69463c` |
| `proof/size-links.jsonl` | `2002ebf4a18ea56210fdc46827d9e4dcebdf616cdc6f4f5bb6bc10a2ccedca21` |
| `size-proof.jsonl` | `1d6142c0d109f3fea2c932c02f1403f1e7a7ec67e6744626b754afc0d87901bd` |
| `size-proof-summary.tsv` | `25e3fb3501a2f2ed388b18378060fd45c103db2369618cc0d9b787050b45e510` |
| `check-corpus.py` | `ec39c8353c80d5ca8190b6a4c96d2cf5dd0b06f57d197d44f36b8574235c6319` |
| `corpus-binary.json` | `a0057135519c8a83a9ccd6df15e399a981453e34779a0edcfb9a8e8fe050f9e6` |
| `glibc-floor-symbols.txt` | `7f5f5868606e8ecb0eced1246c3136ea598e60664e381465a25a6e2229f882b8` |
| `corpus-summary.json` | `b181ee7483b7b942bce0b75cd59951659261eac88b26e57c3b4fb90bbe81f4d2` |
| `corpus-summary.txt` | `e5839fdcbef49d2ebd7dc024059c0ad90916c836c0f25aaf9769b153b4cf943c` |
| `proof/corpus-links.jsonl` | `ffa7ad6b75b617837c2805582d73e7cb371f053571b89ac7faea2eb64c3b01d2` |
| `proof/corpus-0.jsonl` | `d9da35782b0ebc99793a83f30910240dcd326ca84440c4c2d20ed41ffa0ab84d` |
| `proof/corpus-1.jsonl` | `46e61e571d5bb6b71f22777120dfc8aacf91935bd75fb44d33e142bd4f681dd6` |
| `proof/corpus-2.jsonl` | `aa8940277f8ffc8c887f15ef2b9aed6adc3395817dcdaf8d9c9b5421aea44487` |
| `proof/corpus-3.jsonl` | `de412211e185253fd60a906565fac84b3cd45819275bba847a32c43cd5703323` |

## Linker response-file control

The reviewed linker change ran from
`refs/cited/84e195d90212e2d05da198de6c625f9bc70b5383`.
A package in `PKG_CONFIG_PATH` supplied `-z nopack-relative-relocs`
first as a direct `-Wl` argument and then through `-Wl,@` with the
response file’s absolute path.
The original build applied automatic packing after the opt-out inside
the response file. The revised build leaves a link that forwards a
response file on the original argument path. It requires no parsing of
the driver's or linker's response syntax.

| `size-json` link input | Initial C | Revised C | Initial LLVM | Revised LLVM |
|---|---|---|---|---|
| Default | Packed | Packed | Packed | Packed |
| Direct opt-out | Ordinary | Ordinary | Ordinary | Ordinary |
| Response-file opt-out | Packed | Ordinary | Packed | Ordinary |

The response-file control changed from 294,280 to 310,584 stripped
bytes on C and from 281,992 to 298,296 on LLVM, matching the
respective direct opt-outs. Both versions matched Node in every
control, as shipped and stripped.
The respective ELF dumps confirm the relocation encoding and version
needs. The revised focused tests also assert that a supported driver
publishes its packed ELF after a single invocation and a driver rejecting
the option receives one packed attempt followed by one ordinary attempt.
The companion test covers direct, forwarded and driver response arguments.
The full `inner.ts --no-agree` rerun passed the same 13 harnesses.

Default `size-json` shipped and stripped binaries matched the initial
packed build byte for byte. All executable-size controls reproduced their
file sizes or refusals and successful outputs agreed with Node. The
reviewed link timing repeated seven paired measurements and five forced
fallbacks per lane. The raw timing summary includes the ranges.

| Reviewed backend | Ordinary median ms | Packed median ms | Fallback ordinary link median ms | Both fallback links median ms |
|---|---:|---:|---:|---:|
| C | 1,245.3 | 1,234.8 | 1,312.6 | 2,594.0 |
| LLVM | 1,366.5 | 1,237.8 | 1,140.7 | 2,461.6 |

The corpus rerun reproduced all 2,594 build outcomes. All 2,508
successful links kept packed relocations on their first invocation.
All 86 other attempts ended before link. The repeated `nts-bench --count`
run again classified all six smoke rows as launch rows.

| Review artifact path | SHA-256 |
|---|---|
| `review/inner.log` | `6d929d7b09b3cef600060a7062bc47fb180ad29c855aaa047a47aba10b71244a` |
| `review/inner-tests-summary.log` | `d0a1ce37c5899722087ba96108a2656bb49a0427772566cfbb75ac5f6657d633` |
| `review/proof-binary.json` | `ef89b771b16200f589a4caecd77906944dc86d3e6796feecfd4eab1b56793300` |
| `review/proof.py` | `b3cd5a67ddfabc5135a050747335f23166ed4f233c22ab433ea469b37ad655ec` |
| `review/launch-count.jsonl` | `85cb2ae3e8315301709666846bbf0359427bad7bff493e4f4c60f505902f1f2e` |
| `review/response-before.jsonl` | `9d631ee1ef56c81351f6485961c1a32344e0580bbe29b2bf4d1bd944f9f313e7` |
| `review/response.jsonl` | `c12172abba6c0406229c144b50b8e1fd0deae4ba83601e88fb99be485c676eca` |
| `review/proof/response-before/c-default/c-default.elf` | `6703ea36fed34c7e63e0306a8fa59818e7e7a4b6f654e209b37a550aa4f9796c` |
| `review/proof/response-before/c-direct/c-direct.elf` | `b2d006ac44754e199e997e54e4661b8b08d5a692bb4ebf28ff4ee74e9988878e` |
| `review/proof/response-before/c-rsp/c-rsp.elf` | `6703ea36fed34c7e63e0306a8fa59818e7e7a4b6f654e209b37a550aa4f9796c` |
| `review/proof/response-before/llvm-default/llvm-default.elf` | `cebdefcd1f7e4beaec3b7586a0171757843ca7f3d8f75a7e3b2a4064228f3090` |
| `review/proof/response-before/llvm-direct/llvm-direct.elf` | `5f4406903d9e7a1d64dff61be7a2bcc36d95f8ac8a7ee8ac7ac17b62eea96553` |
| `review/proof/response-before/llvm-rsp/llvm-rsp.elf` | `cebdefcd1f7e4beaec3b7586a0171757843ca7f3d8f75a7e3b2a4064228f3090` |
| `review/proof/response/c-default/c-default.elf` | `6703ea36fed34c7e63e0306a8fa59818e7e7a4b6f654e209b37a550aa4f9796c` |
| `review/proof/response/c-direct/c-direct.elf` | `b2d006ac44754e199e997e54e4661b8b08d5a692bb4ebf28ff4ee74e9988878e` |
| `review/proof/response/c-rsp/c-rsp.elf` | `b2d006ac44754e199e997e54e4661b8b08d5a692bb4ebf28ff4ee74e9988878e` |
| `review/proof/response/llvm-default/llvm-default.elf` | `cebdefcd1f7e4beaec3b7586a0171757843ca7f3d8f75a7e3b2a4064228f3090` |
| `review/proof/response/llvm-direct/llvm-direct.elf` | `5f4406903d9e7a1d64dff61be7a2bcc36d95f8ac8a7ee8ac7ac17b62eea96553` |
| `review/proof/response/llvm-rsp/llvm-rsp.elf` | `5f4406903d9e7a1d64dff61be7a2bcc36d95f8ac8a7ee8ac7ac17b62eea96553` |
| `review/proof/size-json/c/size-json-c-ordinary.elf` | `b2d006ac44754e199e997e54e4661b8b08d5a692bb4ebf28ff4ee74e9988878e` |
| `review/proof/size-json/c/size-json-c-untraced.elf` | `6703ea36fed34c7e63e0306a8fa59818e7e7a4b6f654e209b37a550aa4f9796c` |
| `review/proof/size-json/llvm/size-json-llvm-ordinary.elf` | `5f4406903d9e7a1d64dff61be7a2bcc36d95f8ac8a7ee8ac7ac17b62eea96553` |
| `review/proof/size-json/llvm/size-json-llvm-untraced.elf` | `cebdefcd1f7e4beaec3b7586a0171757843ca7f3d8f75a7e3b2a4064228f3090` |
| `review/size-proof.jsonl` | `1d6142c0d109f3fea2c932c02f1403f1e7a7ec67e6744626b754afc0d87901bd` |
| `review/size-proof-summary.tsv` | `6545f957aba014a1f81a65df0fbee0d5845424bfc5e9e0011d6c2da536de8ba3` |
| `review/proof/size-links.jsonl` | `a9bce2489b57d6b1ba1a712f2ddf4cdfe0ed9a536f7d19eb90cf925cac360bcb` |
| `review/corpus-binary.json` | `ef89b771b16200f589a4caecd77906944dc86d3e6796feecfd4eab1b56793300` |
| `review/corpus-summary.json` | `b181ee7483b7b942bce0b75cd59951659261eac88b26e57c3b4fb90bbe81f4d2` |
| `review/proof/corpus-links.jsonl` | `ccbf5ea28585f59658f86510d23bc43cde82f8fff3ca883605d5af4209a1ee96` |
| `review/proof/corpus-0.jsonl` | `d9da35782b0ebc99793a83f30910240dcd326ca84440c4c2d20ed41ffa0ab84d` |
| `review/proof/corpus-1.jsonl` | `46e61e571d5bb6b71f22777120dfc8aacf91935bd75fb44d33e142bd4f681dd6` |
| `review/proof/corpus-2.jsonl` | `aa8940277f8ffc8c887f15ef2b9aed6adc3395817dcdaf8d9c9b5421aea44487` |
| `review/proof/corpus-3.jsonl` | `de412211e185253fd60a906565fac84b3cd45819275bba847a32c43cd5703323` |

## Compiler configuration and auxiliary link output

The second review found two distinct effects of passing a new option and a
private `-o` path to the linker. Clang could read an opt-out from a config
file before the CLI appended the automatic opt-in. GNU ld uses its output
path to name a map requested with `-Map=%`. With a private executable
path, the map stayed in that directory and the publication owner cleaned
it up. [Clang configuration files](https://clang.llvm.org/docs/UsersManual.html#configuration-files)
[GNU ld map output](https://sourceware.org/binutils/docs/ld/Options.html#index-_002dMap_003dmapfile)

The CLI keeps the original invocation and output path for forwarded
resolver arguments and custom compiler or linker options. This covers
hidden relocation policy and auxiliary output requests regardless of the
flag spelling. Automatic packing uses the otherwise unchanged driver
validated by the bundled archive owner. A dry-run driver plan checks for
configuration files and external GCC specs selected by the actual command.
Clang can select a different configuration for a driver alias. The plan
starts no linker. The packed ELF still needs the independent hard glibc
floor before it can be published.

The real `app.cli()` controls stage the existing size-json source under
the project declaring the `pkg-config` dependency. The standard LLVM and C
builds use the same source and strip binary in every arm. `--config=...`
loads `-Wl,-z,nopack-relative-relocs`. The map control passes `-Wl,-Map=%`
and checks for the derived map beside the published executable. This
host’s `pkgconf` escapes `%` in its `--libs` output. The control retains
that spelling and observes the resulting `\program.map`.

| Resolver link input | Prior C | Reviewed C | Prior LLVM | Reviewed LLVM |
|---|---|---|---|---|
| Default | Packed | Packed | Packed | Packed |
| Direct opt-out | Ordinary | Ordinary | Ordinary | Ordinary |
| Response-file opt-out | Ordinary | Ordinary | Ordinary | Ordinary |
| Clang config opt-out | Packed | Ordinary | Packed | Ordinary |
| GNU ld map request | Packed, map absent | Ordinary, 196,010-byte map | Packed, map absent | Ordinary, 202,177-byte map |
| Map request and direct opt-out | Ordinary, 196,010-byte map | Ordinary, 196,010-byte map | Ordinary, 202,177-byte map | Ordinary, 202,177-byte map |

Every control agreed with Node in shipped and stripped form. The config
and map controls use the exact ordinary byte counts from the size table.
The old control binary came from the receipt for
`refs/cited/400b6ba943f87b65f7d21e55bd9c0c7a75ad040f`. The updated compiler
and test harness were built and proved at
`refs/cited/30f8116490e628e9c16eeff714396faf3767d6ce`.
The five focused tests cover the driver plan, resolver inputs, target
selection, ELF version needs and the selected artifact and link sequence.
`inner.ts --no-agree` passed all five phases and 13 harnesses.

The executable-size group reproduced all earlier byte counts and refusals.
Both default size-json binaries matched the initial packed proof byte
for byte in each view. All forced low-floor links published the original
ordinary stripped bytes. The last `nts-bench --count` again emitted a
launch classification for all six smoke rows.

| Backend | Ordinary median ms | Packed median ms | Fallback ordinary link median ms | Both fallback links median ms | Driver plan median ms |
|---|---:|---:|---:|---:|---:|
| C | 1,483.4 | 1,585.4 | 1,821.5 | 3,248.2 | 17.2 |
| LLVM | 1,092.1 | 1,214.4 | 1,049.2 | 2,122.3 | 12.2 |

The linker columns time GNU ld as in the earlier runs. The driver column
measures the seven standalone `-###` invocations of each size-json link
command. The driver invocations left the executable bytes unchanged.

The second corpus rerun reproduced all 2,594 build outcomes. Neither the
resolver guard nor the dry-run check diverted any corpus product from
its first packed link. In total, 2,508 products linked once with packing
and 86 attempts ended before link. No natural ordinary relink occurred.

| Second review artifact path | SHA-256 |
|---|---|
| `review/final-source-proof.json` | `c88665fe857627c17125b5eaae2d5a8f9ed57bf3bb72cd625bfef8e51acedeeb` |
| `review2/inner.log` | `286ccb0f1c0f94f7e8094b42b8e8c7ccf4ba2057c1e67ad6b86b8ae358e1e0be` |
| `review2/inner-tests-summary.log` | `9f04006c157eee12b7b439cd4e81454b2a308ccc5c575fc18965903517a3f8cb` |
| `review2/proof-binary.json` | `377cd7e13b174b525ec02b4c7240af69456cc11ccd0a4dc1f209bb0078e9467f` |
| `review2/proof.py` | `d628a435bb6a009a2cc7cd65f71fa502c5f7ba2c94f491a6a1fa97d3f9848f94` |
| `review2/launch-count.jsonl` | `85cb2ae3e8315301709666846bbf0359427bad7bff493e4f4c60f505902f1f2e` |
| `review2/response-before.jsonl` | `41345f0b99b9f8487ee3cca34762d3dcd184b0f944c5e5375f9c21e3c211a587` |
| `review2/response.jsonl` | `a6b8d0f986cec8cba289f35b6085a20a6b2b4ec7d0298158e8c074b6f594a7ec` |
| `review2/proof/response-before/c-config/c-config.elf` | `6703ea36fed34c7e63e0306a8fa59818e7e7a4b6f654e209b37a550aa4f9796c` |
| `review2/proof/response-before/c-map/c-map.elf` | `6703ea36fed34c7e63e0306a8fa59818e7e7a4b6f654e209b37a550aa4f9796c` |
| `review2/proof/response/c-config/c-config.elf` | `b2d006ac44754e199e997e54e4661b8b08d5a692bb4ebf28ff4ee74e9988878e` |
| `review2/proof/response/c-map/c-map.elf` | `b2d006ac44754e199e997e54e4661b8b08d5a692bb4ebf28ff4ee74e9988878e` |
| `review2/proof/response/c-map/c-map.map` | `ff16809b8d2f1cac4cc5991215aeb613fb2c760eb1b7c4c5514895b3b1ea3da6` |
| `review2/proof/response-before/llvm-config/llvm-config.elf` | `cebdefcd1f7e4beaec3b7586a0171757843ca7f3d8f75a7e3b2a4064228f3090` |
| `review2/proof/response-before/llvm-map/llvm-map.elf` | `cebdefcd1f7e4beaec3b7586a0171757843ca7f3d8f75a7e3b2a4064228f3090` |
| `review2/proof/response/llvm-config/llvm-config.elf` | `5f4406903d9e7a1d64dff61be7a2bcc36d95f8ac8a7ee8ac7ac17b62eea96553` |
| `review2/proof/response/llvm-map/llvm-map.elf` | `5f4406903d9e7a1d64dff61be7a2bcc36d95f8ac8a7ee8ac7ac17b62eea96553` |
| `review2/proof/response/llvm-map/llvm-map.map` | `783c5f8170c985564e8e2d93a1ffa7833462caf0153d055eecaf9bb521210ca0` |
| `review2/size-proof.jsonl` | `1d6142c0d109f3fea2c932c02f1403f1e7a7ec67e6744626b754afc0d87901bd` |
| `review2/size-proof-summary.tsv` | `bf01bebd9948e5b2dcd8cbba77667cbe5e5d11c09b89938b17be90ff93089de3` |
| `review2/proof/size-links.jsonl` | `1a0a6d59432055be4171481e667a3c1fc5fefa4dfc803314b8996a10752c80ac` |
| `review2/proof/driver-plan-times.jsonl` | `7f36afd82a3270c670c2cad70a62b35aea7f1b351cd6e4a676caecd02c16c259` |
| `review2/proof/size-json/c/driver-plan.txt` | `1920c996a3c22d63de4637b531920e3112b1031cfc5bf7d1205ef0b4684f3dad` |
| `review2/proof/size-json/c/size-json-c-untraced.elf` | `6703ea36fed34c7e63e0306a8fa59818e7e7a4b6f654e209b37a550aa4f9796c` |
| `review2/proof/size-json/llvm/driver-plan.txt` | `a702f3f853c27c4609a3ff970a898449e2158344d6ec0ecac3e3f9426dc81149` |
| `review2/proof/size-json/llvm/size-json-llvm-untraced.elf` | `cebdefcd1f7e4beaec3b7586a0171757843ca7f3d8f75a7e3b2a4064228f3090` |
| `review2/corpus-binary.json` | `377cd7e13b174b525ec02b4c7240af69456cc11ccd0a4dc1f209bb0078e9467f` |
| `review2/corpus-summary.json` | `b181ee7483b7b942bce0b75cd59951659261eac88b26e57c3b4fb90bbe81f4d2` |
| `review2/proof/corpus-links.jsonl` | `7bbde748008232db74d36d1dbdc0e795e1e629d1622a5d2f21787177517f0a64` |
| `review2/proof/corpus-0.jsonl` | `d9da35782b0ebc99793a83f30910240dcd326ca84440c4c2d20ed41ffa0ab84d` |
| `review2/proof/corpus-1.jsonl` | `46e61e571d5bb6b71f22777120dfc8aacf91935bd75fb44d33e142bd4f681dd6` |
| `review2/proof/corpus-2.jsonl` | `aa8940277f8ffc8c887f15ef2b9aed6adc3395817dcdaf8d9c9b5421aea44487` |
| `review2/proof/corpus-3.jsonl` | `de412211e185253fd60a906565fac84b3cd45819275bba847a32c43cd5703323` |

## Executable build regression

`packed_relocations_cover_the_executable_link` builds a Linux GNU C
executable through `nts build`. A native call to `arc4random` supplies an
independent hard glibc 2.36 requirement. The test probes the host linker
for RELR and output-relative maps before it runs the product controls.

The default product must carry RELR. A pkg-config map request must yield
an ordinary executable and leave its map beside the product. A pkg-config
Clang config opt-out must also yield an ordinary executable. The last two
controls build with a custom option in `CC` and a private copy of Clang
invoked as `cc` that loads a scalar option from `clang.cfg`. Both must retain
the ordinary link. The `cc` name keeps ThinLTO off for the private compiler. The latter uses a config that the archive owner can validate, so
its result exercises the driver-plan check in the production link path.

| Temporary change to the executable link | Failing controls |
|---|---|
| Pass an empty resolver flag slice to eligibility | Map RELR and map location |
| Accept any driver as validated | Custom `CC` option |
| Bypass the driver-plan check | Implicit Clang config |
| Disable the automatic packing condition | Default RELR |
| Bypass both resolver flag and driver-plan checks | Explicit and implicit Clang configs, map RELR and map location |

The dependency flag and driver-plan checks both protect the explicit
Clang config. The isolated resolver mutation broke only the map arm.
The two bypasses together also triggered the explicit config assertion.
The fixture passed with the original code before and after the mutations.

The production tree is unchanged from the previous proved submission at
`refs/cited/dfec5756a6cac14140fe3f8dafed7a2b9256ecd2`.
The restored compiler at the test revision
`refs/cited/d27a0bc545f6a5bdcc14db13eb4e7490eb552118` has the same source
and executable digests as the earlier size and loader proof.
All 13 selected Rust harnesses and the other phases of
`inner.ts --no-agree` passed after the fixture and the original source
were restored.

| Third review artifact path | SHA-256 |
|---|---|
| `review2/final-source-proof.json` | `61847a98bf0e8bbddd1c5493da67417e39f115e3ab28f3bb959b60c2a6f72d1d` |
| `review3/focus.log` | `dbd475b171869d7ac4c1eb5f24e59f6fa33a23c933c4a484d983204f670ee8f2` |
| `review3/focused-before.log` | `89255b8910ca507638b11e945e032223c017a6ff84b69db7984547857bed3be3` |
| `review3/focused-restored.log` | `ea96319f02ffe4b3e9fb405760e26e342f48292a0b82978b5c35174f7f2fc472` |
| `review3/mutations.tsv` | `0c35d0149757bbe9e0b02eb8018a0835af6155b196c4796f36a36bb5b854ebf8` |
| `review3/resolver-flags.log` | `6df6d01499b10c1e2194e921c910ab0c779b96ae1bf1a0e6d0ecbed168cda04f` |
| `review3/driver-validation.log` | `ef822d117a2d5bb31e32544e0a6f0da2c1cdddd664770780c5eca514b42c135d` |
| `review3/driver-plan.log` | `405518916e31ce79ab86db447a42859c86ce7851789377f5e26663db7a1ba4b0` |
| `review3/disabled.log` | `9160d9a10c039a6ffd0266670c42e2a5bfe5ff3876f7794cee71bd4524cd1d2c` |
| `review3/resolver-and-plan.log` | `8ba3e5ff0c4818098f5d97c64f857847a1d433c5bbfcf15ada2b0dd61dffee4a` |
| `review3/proof-binary.json` | `7a6277114cd20561e9cb0bf2fd50d689c6f10855925aa351c86898a1a5ee3e90` |
| `review3/restored-binary.json` | `7a6277114cd20561e9cb0bf2fd50d689c6f10855925aa351c86898a1a5ee3e90` |
| `review3/mutate.py` | `3d9925286910fb1fa6047880224b77edaec51bd0508c5ad672f0c21f33153e2e` |
| `review3/mutations.sh` | `d862d8d3710b559e47394edbfd1688fca176849a0b57654ed8e3b9c189d88d74` |
| `review3/inner.log` | `025d6dde06b1a98d942da82e422bfe442693d6ed9180288f0ec21fe1d9427f80` |
| `review3/focus-artifacts.json` | `7c5b0de893af40f7dd6d896163247daff67124d479009e12e7367f28aca7d709` |
