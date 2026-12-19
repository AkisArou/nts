# Strings

**Status:** an approved design. Stages 0, A, B and D are built.

## What a string is

On native, a string is a 24-byte common header (descriptor, count, flags,
length), then a data pointer and cached-hash word. Inline storage follows the
hash. The pointer addresses the string's contiguous UTF-16 code units, either
as Latin-1 bytes or as 16-bit units. A view keeps its backing storage's width.
The JVM uses `java.lang.String`, which has the same one-or-two-byte shape.
Wasm's representation is decided when Wasm resumes
([wasm.md](../targets/wasm.md)).

## What is built

| stage | what | landed |
|---|---|---|
| 0 | the microbenchmark rows: `str-append-loop`, `str-append-length`, `str-slice-keep`, `str-index-read`, `str-to-number`, `json-quote`, and others | yes |
| A | one fast number formatter (zmij) behind every sink | yes |
| B | a string only appended is built where it is appended (destination passing); helpers append numbers, units and slices without a temporary | yes |
| — | in-place append when the string is uniquely owned; a cached hash; literal hashes cached on first use; SIMD JSON quoting | yes |
| C | allocation: now part of [memory](memory.md) | see there |
| D | a data pointer, retained slices, and proved content and termination flags | yes |

## Stage D: the header carries what the hot operations ask

**One always-valid data pointer,** as JavaScriptCore has. An ordinary string
points into its own inline storage. A literal points to read-only data, a
slice into its owner, and an adopted or external string into storage someone
else manages. Every kind then shares one access path, and a slice no longer
needs a copy.

- **The cost:** an additional pointer. The inline payload starts at byte 36,
  and every read uses the pointer. The benchmark rows track the resulting
  instruction and allocation costs.
- **Slices own their owner:** a slice retains and releases the string it
  points into, never lets that owner be mutated in place, and collapses nested
  owners. When a short range would pin a disproportionate backing allocation,
  it owns a copy. A range also copies when the lifetime of its source cannot
  cover the result, as with a slice of a frame string that can escape.
- **Short ranges copy:** a range whose units and terminator fit the slice's
  own allocation class (11 Latin-1 units or 5 two-byte units) is copied into
  an ordinary string of that class. It costs no more memory than the slice,
  and it neither retains an owner nor reads through one.
- **Foreign code:** NUL-terminated UTF-8 and UTF-16 conversions lend the
  existing storage only when its termination and encoding permit it. A slice
  answers a terminated copy. Length-delimited views continue to read the
  underlying units directly, including embedded NUL and lone surrogates.

**Flags that record proved content facts,** each computed only where the
data is already being read (no extra pass). Appends and concatenation never
compute them: a concatenation's first consumer proves what it needs in one
scan, which later consumers reuse.

| flag | set when | kept through |
|---|---|---|
| ASCII | a literal, a decode, a copy that already scans, or a consumer's scan | slices |
| JSON-clean (no control character, quote or backslash) | the copy or classification that already runs | slices; skipping escaping also needs well-formed |
| NUL-free (no zero unit) | the same scans | slices; lending a C string in place needs it |
| well-formed UTF-16 | every Latin-1 string; validated decodes; literals | a slice only after checking its two ends (`"𐀀".slice(0, 1)` is not well-formed) |

A flag means one of three things:

- **Plain,** with neither the prefix nor the exact flag, set means proved and
  clear means unknown. A literal's flags are exact, since its text never
  changes.
- **With the prefix flag (`NTS_STRING_PREFIX`),** the flags are exact, true
  and false alike, over the first `L` units, and say nothing about the rest.
  `L` is kept in the hash word, which a string under the prefix flag has not
  used yet. A consumer that needs a fact (`nts_str_proved`) scans only from
  `L` to the end, then moves `L` there, so a loop that appends and consumes
  in turn does work in proportion to what was appended, not to the whole
  string. A two-byte scan holds back only the string's final unit when it is
  a high surrogate, the one unit whose pair may still arrive. A high
  surrogate followed by any unit is settled and inside the prefix:
  `{0xD800, 0xD800}` proves a prefix of length 1, ill-formed. A grown copy
  starts with no prefix, so its first consumer scans it whole, at most once
  per doubling. Caching a string's hash settles it and ends the prefix,
  since the hash takes the word: a prefix that covered the whole string
  becomes exact facts (below), and a shorter one is dropped, leaving the
  string plain. Hashing never settles an immortal header: a frame string
  keeps its prefix through every lookup and never reaches exact facts. A
  static string's flags are never written. A compiled literal is constant
  data (`NTS_STRING_LITERAL`) whose hash word is its index into the
  program's literal hash table; the runtime's own static strings are
  writable and keep the hash in their own word. Either word, zero until
  then, takes the hash on first use, by a relaxed atomic store of the same
  bits from any thread ([hashing](hashing.md), design point 5).
- **With the exact flag (`NTS_STRING_EXACT`),** the four content flags are
  exact over the whole string, true and false alike, so a clear flag means
  known false. Only a string whose hash is cached (`NTS_HASHED`) carries it,
  and such a string is never written again, so the facts cannot go stale.
  `nts_hash_string` sets it as it caches the hash of a string whose proved
  prefix covers its whole length, and `nts_str_scan_facts` sets it when it
  scans a hashed string, recording the whole string's facts, a final lone
  high surrogate included. A settled
  string is therefore scanned at most once, however many consumers ask it
  for a fact it lacks.

Every reader goes through `nts_str_facts` (what is proved without work) or
`nts_str_proved` (which scans the unproved suffix, and never scans a literal
or a string with exact facts), so an absent fact reads as unknown unless the
string's facts are exact.

**Termination is established by the borrow.** Every allocator leaves room
for one unit past the length, and no maker writes a terminator into it. A C
or UTF-16 borrow of an inline string stores the terminator there and lends
the storage; it records `NTS_STRING_TERMINATED` only when the string can no
longer grow, since an append would overwrite the terminator. Slices,
adopted strings and literals' read-only data are never written: a literal is
emitted terminated, and a slice answers a terminated copy.

The flags stay apart from the collector's bits and from the hashed and grown
settlement rule: hashing clears `NTS_GROWN`, so a hashed string is never
appended into.

**No small-string optimization in the value itself.** Payloads are already
inline, and small strings are cached. Characters inside the 16-byte value would
change calling conventions, containers and erased values. Revisit only if an
allocation census shows short escaping strings dominate once allocations are
removed.

## Stage E: fewer passes and fewer temporaries

nts's advantage is not that it can reuse a string's storage: SpiderMonkey and
Hermes reuse growing buffers under a tracing collector too. **The advantage is
removing allocations and passes entirely,** which an ahead-of-time compiler with
types can prove: borrow spans, pass destinations, allocate a known
concatenation once, skip counts on proved borrows, and use frames for bounded
results.

| work | gain | rows |
|---|---|---|
| copy and classify in one pass (escaping, scanning) | one read instead of two per character; not a timing promise | `json-quote`, serialization rows, short and long, both widths, rare and dense escapes |
| `a + b + c` and templates in one exact-size allocation | no intermediate strings | `str-concat-pair`, `str-template`, `str-join`; mixed widths, aliases |
| finish lowering `out += s.slice(a, b)` onto the existing `nts_str_append_slice` | no substring built to be appended | slice-and-append, self-append, overlap, width promotion |
| search kernels (`indexOf`, `includes`): a tiny-input path, a SIMD prefilter, a robust fallback | fewer candidates; predictable worst cases | `str-index-of`, absent needles, repeated prefixes; matches stay unit-aligned |
| `split`: build the result in one pass (today it counts, then scans again) | one pass | split rows; empty separator, limits |
| case conversion returns an unchanged string as is | no allocation | `case-convert` and the Unicode rows ([unicode.md](unicode.md)) |

Order and conversions are kept exactly. A concatenation converts its operands
left to right, as written, so evaluating every operand first would change
getters and exceptions. Growth keeps the old storage alive until the append
has finished reading it.

Concatenation, repeat, padding and join raise `RangeError` with the message
`Invalid string length` when the result would exceed the string length limit.
Fused concatenations keep the length check for each original operation at its
evaluation point. A failed append leaves the value being assigned intact.
The checks never cost a string-building optimization:

- Past the limit a native string-building helper answers one immortal
  refused string instead of building one. Its length is past the limit, so
  every append or concatenation it reaches refuses in turn on the path it
  already takes past the limit, and the path with room gains nothing.
- The compiler tests for the refused string once for a run of
  string-building operations whose only effects are their appends: where the
  run's string is first seen. That is before the first effect, escape (a
  store, a call argument, a return, a throw or a yield), observation (a
  length, an index, a comparison, a switch, a hash or a key), loop back-edge
  whose body has an effect, or the end of the function. A later test stands
  for an earlier one only where it throws to the same handler with the same
  state, so an inner `catch` and a local assigned between the two keep the
  earlier test, in a run and in a fused chain alike. The test reads the
  string's length, past the limit only for the refused string, rather than
  comparing its address, which would hold a register across the run.
- A function's `#into` variant, which appends onto its caller's string,
  answers the refused string and carries no test; its caller's run covers it.
  So do the JSON writers, which `JSON.stringify` tests once, and an error's
  printer (`name: message`). The runtime forwards a printer's refusal to the
  conversion that called it, which tests it, and an array's text carries an
  element's.
- Preparation rejects a program whose lowering lets a string that may be
  refused reach anything but its test, a carrier, or the answer of a function
  whose callers test it.
- In checked builds every runtime entry that reads a string's units or length
  asserts that it was not handed the refused string.
- A runtime helper's answer that is only appended (`out + String(n)`, a
  character, a slice, a quoted string) is checked against its known bound
  first, and only when that check fails is the answer made and measured
  exactly, on the cold path; the append itself stays fused into the helper.
- The JVM answers null past the limit, and its refusing helpers carry a null
  as the native helpers carry the refused string.

## What not to do

- **No UTF-8 storage.**
- **No ropes at run time** unless a row proves them. A rope also cannot supply
  stage D's contiguous data pointer, so the first choice is an internal
  segmented builder that materializes an ordinary string when needed. Bun's
  lead on `json-serialize` is thought to come from a rope that is never
  flattened, which is not verified: measure before the representation follows
  it.
- **No `invokedynamic` concatenation on the JVM;** destination passing beats it
  there.

## Evidence

The string microbenchmarks the stages are held to are
[in the records](../records/notebooks/studies/primitives-string-bench.md).
The design follows an inventory of nts's string operations, a
state-of-the-art study and an outside research review, each checked against
the code.

## Decisions

- The string design is approved, in the order this page gives: the
  microbenchmark matrix, the number formatter, destination passing, allocation,
  the header, the escape primitive, Wasm strings, then parse regions. Strings
  are never stored as UTF-8, and there are no run-time ropes unless a row
  proves them ([log](../records/notebooks/decisions-log.md#strings-10-22)).
- The large-owner rule compares the selected bytes with the ultimate
  counted heap backing's byte charge after its inline header, including
  unused capacity and allocator rounding. It copies when the backing crosses
  `NTS_STRING_SLICE_MIN_BACKING` and the range needs less than the fraction
  set by `NTS_STRING_SLICE_RETAIN_RATIO`. Owners reclaimed with their slice
  at a region reset or with the bump provider share the backing when their
  lifetimes permit it. The neighboring cases and the forced-sharing control
  are in `~/.cache/nts-scratch/1129/after/retention.tsv` (SHA-256
  `ec148c92d84fbb649e0d9389dc4ffce0bbb3f44f5333ea8ad7288060ca4b2cba`)
  and `~/.cache/nts-scratch/1129/share-huge.tsv` (SHA-256
  `9b38934f581da81832287712ede1b2b7588b1262411cc512def7c69d38a55827`).
- Content facts are proved lazily, over a prefix: appends keep no fact,
  and a consumer scans only the units past the proved prefix. Recording
  facts by settling the string forced a copy on the next append, and
  keeping them per append cost every append
  ([log](../records/notebooks/decisions-log.md#string-facts-are-proved-over-a-prefix-12-05)).
- The always-valid data pointer is the final native string layout. Its
  residual cost on `str-concat-pair`, `str-slice-keep`,
  `str-slice-keep-huge`, `str-template` and `clbg-k-nucleotide` is accepted
  as the price of one read path for every string kind. No tagged layout is
  measured, and the compiler gets no storage-kind fact to skip the pointer
  ([log](../records/notebooks/decisions-log.md#the-string-data-pointer-is-the-final-layout-12-05)).
- The peak RSS cost of the data pointer is accepted for the C and LLVM
  launch rows `rss-clbg-k-nucleotide-16384` and
  `rss-clbg-k-nucleotide-32768`.
  [Decision](../records/notebooks/decisions-log.md#accept-the-k-nucleotide-peak-rss-rise-12-17)
  [Evidence](../records/1581-k-nucleotide-peak-rss.md)
- The compiler uses Node's maximum string length of 536,870,888 UTF-16 code
  units for C, LLVM, N-API, the JVM and the rebuilt Wasm backend. One compiler
  constant sets this language limit. A program records the limit it is built
  for, which only a backend's tests lower, to reach it in kilobytes. The native
  runtime is compiled for the same limit, and a program that builds strings
  links only against a runtime compiled for its own; one that builds none can
  link without the runtime. The JVM runtime holds no limit: the program
  passes its own to each refusing helper. `NTS_MAX_LENGTH` bounds runtime
  storage.
  [Decision record](../records/notebooks/decisions-log.md#share-nodes-maximum-string-length-across-backends-12-15)
- A native refusal is one immortal refused string, not null: it carries
  through every later append at no cost to the path with room, and the
  compiler tests for it once per run of string-building operations, where the
  string is first seen. Lowering an empty-string test to a length test is
  rejected
  ([log](../records/notebooks/decisions-log.md#a-refusal-is-one-immortal-string-12-16)).
- A string the compiler builds itself (a JSON writer's, an error's text, a
  console line) is tested as a program's is: once, where it is answered, and
  the verifier rejects one that escapes untested
  ([log](../records/notebooks/decisions-log.md#synthesized-strings-carry-their-refusal-to-one-test-12-17)).

## Rows

### strings

- `jetstream-string-unpack-code-sp`
- `str-append-length`
- `str-append-loop`
- `str-compare`
- `str-concat-pair`
- `str-equal`
- `str-index-of`
- `str-index-read`
- `str-join`
- `str-search-defaults`
- `str-slice-keep`
- `str-slice-keep-huge`
- `str-split`
- `str-template`
- `strings`
- `substrings`
