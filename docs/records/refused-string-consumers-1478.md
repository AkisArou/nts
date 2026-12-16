# Who can be handed the refused string

An audit for [#1478](https://github.com/AkisArou/nts/issues/1478). The native
runtimes answer one immortal string, `nts_string_refused` (named for its limit,
`nts_string_refused_<units>`), where an operation would build a string longer
than the program's limit. The design is in
[strings](../foundations/strings.md#stage-e-fewer-passes-and-fewer-temporaries). This record lists every
runtime entry that can receive that string and what each does with it. It
records the tree at the commit that adds it.

## Producers: entries that answer it

| Entry | When |
|---|---|
| `nts_concat` | the operands' total passes the limit; a refused operand (length limit + 1) always does |
| `nts_str_append` and `nts_str_concat_grown` | growth past the limit (`nts_str_grow` answers null inside the runtime, and the `_grown` half answers the refused string) |
| the number, char code, `at`, char `at`, slice and JSON-quote appends, both `append` and `concat` forms | the same growth path |
| `nts_str_regrow` (an append of nothing) | its operand is refused |
| `nts_array_join_num_bounded`, `nts_array_join_str_bounded`, `nts_view_join_bounded` | the joined total passes the limit |
| a fused copy (`str.concat.parts`), emitted inline by C and LLVM | the summed part lengths pass the limit; nothing is allocated or written |
| a destination variant (`#into`) called directly | an append it makes for its caller refuses; the variant has no test of its own |

`nts_concat_into`, called with a destination, makes no test: its caller sized
the destination from lengths it proved, so it is not a producer.
`nts_str_repeat`, `nts_str_pad_start` and `nts_str_pad_end` are not producers
either: the program compares the measured product or target with the limit
before the call and throws there.

## Carriers: entries that refuse in turn when handed it

`string_limit::carries` names the operand positions an entry only measures:

| Entry | Positions | Why it reads no unit |
|---|---|---|
| `Concat`, `ConcatParts` (fused copy) | every operand | the sum of lengths is compared first |
| `nts_concat`, `nts_str_append`, `nts_str_concat_grown` | both | the total is compared before units are read; the refused string is never grown in place, since it is static, not grown |
| the number, char code, `at`, char `at`, slice and JSON-quote appends | the string appended to (0) | its length plus anything passes the limit |

A carrier's answer is the refused string again, so one test at the end of a
run of carriers tests them all (`refusal_spans`). A refused operand handed
over to be consumed is retired once: its retire is a no-op, since it is
immortal.

## Neutral entries

- Retain, release and retire: immortal, so each is a no-op.
- The refusal test itself: on C and LLVM, a read of the answer's length,
  past the limit only for the refused string; on the JVM, a null compare.
- `nts_cstring_release`, `nts_utf16_release`, `nts_hstring_release`,
  `nts_string_unlend`: they release what a reader lent, so they never see a
  refusal that a reader did not see first.

## Everything else asserts it is never handed it

Every other runtime entry with a string parameter begins with
`NTS_NOT_REFUSED(s)` for each string it reads. Under AddressSanitizer or
`NTS_CHECK_REFUSED` that stops the program, naming the entry; otherwise it
compiles to nothing. The assertion lines by file:

| File | Assertions |
|---|---|
| `runtime/c/nts_runtime.c` | 103 |
| `runtime/c/nts_json.c` | 9 |
| `runtime/c/nts_normalize.c` | 6 |
| `runtime/c/nts_unicode.c` | 5 |
| `runtime/c/nts_winrt.c` | 5 |
| `runtime/c/nts_cf_host.c` | 1 |

These entries are unreachable with a refusal because a span of carriers ends,
with its one test, before the first of the following:

- an effect;
- an escape (store, call argument, return, throw, yield);
- an observation (length, index, comparison, switch, hash, key);
- a loop back-edge whose body has an effect;
- the function's end.

`tests/programs/overlong-string-results-raise` holds one case per kind, each
beside a control under the limit. Yield is the exception: it waits on
[#1636](https://github.com/AkisArou/nts/issues/1636), where a generator's
throw out of `next()` answers done. The small-limit tests run every case on
C, LLVM and the JVM at a limit of 4096:

- `compiler/codegen/llvm/tests/string_limit.rs`;
- `compiler/codegen/jvm/tests/string_limit.rs`.

## The JVM

The JVM has no refused string. `concatWithin`, `appendWithin` and
`appendCharCodeWithin` answer null past the limit they are passed, and a null
operand carries the same way. The program tests `== null` where a native
program tests for the refused string. Any other runtime method handed null
throws `NullPointerException`, which the small-limit tests would show as a
wrong answer.

## Every route that compiles or links the native runtime

A program that builds strings names its limit at link time with
`NTS_STRING_LIMIT_IS(<units>)` (`string_limit::builds_strings`). In C this is a
static assertion and a kept reference to `nts_string_refused_<units>`. In LLVM
it is an `@llvm.used` witness of the same symbol. Such a program, built for
another limit than its runtime, fails to compile (C) or to link (C and LLVM). A
program that builds no string cannot tell one limit from another. It names
none, so it can still link without the runtime.

No route defines `NTS_STRING_LIMIT`, so each builds the runtime at the header's
default:

- the CLI's build (`tooling/cli/src/main.rs`), including its compiled-object
  reuse, keyed by the compile arguments;
- the differential harness (`tooling/differential/src/lib.rs`), whose cached
  runtime objects are keyed by source and flags;
- `nts-bench`;
- the N-API addon build;
- the C and LLVM test harnesses;
- the conformance and census scripts.

Only `compiler/codegen/llvm/tests/string_limit.rs` passes
`-DNTS_STRING_LIMIT`. It proves both failures against the default runtime, and
a matched link.
