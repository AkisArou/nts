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
| a JSON writer (`#json`) called directly | a concatenation it makes onto its `out` refuses; `JSON.stringify` tests the one string it answers |
| an error's printer (`<layout>@toString`) | `name: message` passes the limit; a devirtualized conversion tests the call's answer |
| `nts_value_to_string` | an error's printer, called through its descriptor, answered the refused string; the conversion tests it (`printer_text`) |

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
| `nts_array_to_string` | an element's text | an element printed as the refused string ends the join, which answers it |

A carrier's answer is the refused string again, so one test at the end of a
run of carriers tests them all (`refusal_spans`). A refused operand handed
over to be consumed is retired once: its retire is a no-op, since it is
immortal.

## Strings the compiler builds without a test

Lowering tests each string it builds where it builds it, except where the
string goes only to a carrier: a JSON writer's `out` and answer, and an error
printer's answer. A runtime helper the program calls by name (`@ntsAbi
intrinsic`) is tested as the compiler's own calls are. `string_limit::untested`
checks what lowering produced, before any pass, and preparation refuses a
program it rejects. A string may be refused where nothing bounds it below the
limit: its bounds are `storage::StringSpans`, which follows a chain of
concatenations to its end (a many-argument `String.fromCharCode` is one call
per argument), where a point query (`string_span`) stops after eight. It
follows every string that may be refused through
carriers, block arguments, call arguments and the answers of the functions
that return it. A read the string's passing test dominates is not followed;
any other use is rejected. An exported function's answer is rejected too,
since it goes to the host. It runs on lowering's output because later passes
keep their tests by their own rules (`refusal_spans`, `destinations`), and one
can hide a bound lowering knew: an async function's string held in its frame
is a field read whose length nothing records.

The runtime boundary is not in the HIR. A printer's answer reaches compiled
code through `nts_value_to_string` (directly, or through
`nts_array_to_string`, which carries it), and every compiled call of it that
converts a value that may be an object is `printer_text`'s, which tests the
answer. `string_limit::settle` drops the test once printers are decided where
nothing can refuse: the conversion became a direct call of a printer that
answers no refusal (a class's own `toString`) or a constant, or no error's
`name: message` can pass the limit. `printed::errors_can_refuse` decides the
last from every write of an error's `name` and `message` (a `FieldSet` or an
`OpenFieldSet` arm; a write through an erased object is refused), so a
program whose only errors are the compiler's own short ones keeps no test.
`untested` reads the same proof, so a printer's answer it accepts untested is
the one whose test `settle` dropped.
The other compiled call, a property key's conversion, formats only primitives.
A conversion reached through `String(x)`, an error's message, a template or
`+` is predicted to throw, as a printer's own raise is. A conversion reached
another way (`normalize`'s form, a computed key) shares the printer-poll
prediction's gap.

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
operand carries the same way. An error's printer answers null past the limit,
and `NtsValue.arrayText` carries an element's null to its answer. The program tests `== null` where a native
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
