# JSON

How `JSON.stringify` and `JSON.parse` are compiled, and what they promise. The
output must match node's byte for byte; the cost must beat node's and Bun's.

## Writing: `JSON.stringify`

A typed program has already answered the questions the specification's
`SerializeJSONProperty` asks of each value at run time. So
`JSON.stringify(x)`, where the program states `x`'s type, becomes a writer the
compiler generates for that type, as ordinary HIR, which every backend runs
unchanged (`compiler/core/src/hir/lower/json.rs`):

- an object writes its keys as constants the compiler quoted (`{"id":`,
  `,"name":`) and each member by its type's rule; a nested object calls its
  type's writer, and an array loops over its element's;
- a number writes its shortest digits, and `null` where it is not finite;
- a string is quoted by the runtime's escape kernel where the backend has one
  (SIMD on C and LLVM, bulk span appends on the JVM), and by a generated loop
  elsewhere;
- a reference that may be `null` writes `null`; absent or `undefined` members
  are omitted, and an `undefined` array element writes `null`.

The writers pass their destination through the nested calls. Native writes
into the result in place. The JVM starts with a compact builder, retains
whole large string parts as the output grows, and joins the parts when an
ordinary string is needed.

**What the type leaves open is asked of the value.** An erased value (`any`,
`unknown`, a union of unlike members) and a recursive type are written by a
walk (`json/walk.rs`), which joins the same writers:

- the walk asks an erased value for its kind, and an object for its layout;
  each layout the program can erase has the writer its static type would use,
  so an object is written by one rule however it is reached;
- one array holds what the walk knows: the containers it is inside, by which a
  cycle is found and named in V8's words, and a failure, which every writer
  passes on and the call throws;
- a value no type asks this of pays nothing: a writer that meets no erased and
  no recursive value takes no such array.

**A fixed numeric indent** (`JSON.stringify(x, null, 2)`) specializes the
typed writers for the gap and the container depth. Their literals carry the
line breaks, spaces and quoted keys together. Empty containers stay on one
line, including objects whose members were all omitted. Computed gaps, string
gaps, values requiring the walk, and types beyond the specialization's depth
bound use the compact writers and the runtime formatter (`nts_json_indent`).

**Refused by name,** in the program or, where only the value says so, when the
writer meets it: a replacer, `toJSON` and with it `Date`, a getter, and an
object whose keys, or their order, its layout does not hold; and

- an entry of a record that is not of the kind the record's type states: a
  `Record<string, number>` is a `Record<string, unknown>` too, and any value is
  written to it through that type;
- a null reference of a type a generic computes from its type parameters, `T[K]`
  or a conditional: `null` and `undefined` are one null pointer and are written
  differently. A type parameter's own is written right, because `string | null`
  and `string | undefined` get a copy each.

## Reading: `JSON.parse`

**`JSON.parse(text) as T`**, `T` a plain object type, is a parser the compiler
generates for `T` (`compiler/core/src/hir/lower/json_parse.rs`). On C, LLVM
and the JVM it is built; on Wasm it is declined by name until its kernels
exist.

- **One boundary decision.** `typed_parse` says a node is this boundary: the
  global `JSON`'s checked `parse` (a `JSON` the program declares is its own),
  a text argument typed `string`, an omitted or explicitly absent reviver,
  and an assertion (`as T`, `<T>`) to a plain object type. The cast-face
  collector, assertion lowering and synchronous effects all read that one
  answer, so this cast makes no face and `T` keeps its own layout elsewhere.
  Any other cast of an erased value keeps its face and its field-family reads.
- **The whole text is checked first.** The runtime's scan
  (`runtime/c/nts_json.c`) validates the complete grammar before any of `T` is
  read, so invalid JSON is always a `SyntaxError`, with V8's message word for
  word. It writes a tape: each value's kind, span, and for a container its
  end and count. Nesting is a heap stack: no depth limit beyond memory.
- **One reader per type**, ordinary HIR over the tape, building the layout
  directly with no intermediate tree. An object reader finds each declared
  key's last value (a duplicate key takes the final value, and only that one
  is checked), skips an undeclared value in one step however deep it is, and
  reads the members in declaration order. An array reader allocates the
  counted length. A number is read by the runtime's decimal kernel, a string
  copied once, unescaped where it has an escape.
- **A mismatch is a `TypeError` naming the JSON path**:
  `JSON.parse as Row: $.rows[3].id: expected a number, found a string`, or
  `...: missing the property "id"`. Readers never raise: they answer null with
  the message in the parse's failure cell, and the boundary throws in the
  function the program wrote.
- **Admitted members:** `number`, `string`, `boolean`, `null`, nested plain
  objects, arrays of admitted types, `X | null` and optional members. Refused
  by name: a class as `T`, methods and accessors, literal, enum and other
  union types, tuples, `Map`, `Date`, `bigint`, a top-level array, and a
  recursive type, whose depth the type does not bound.
- **Key order and undeclared keys** are kept only where the program can
  observe them. A reader keeps neither, so a parse whose results the program
  can observe that way is refused by name. Observers are own-key reflection
  (`Object.keys` and its family, `Reflect.ownKeys`, `hasOwnProperty`,
  `for...in`, object spread, `in`, an object pattern's rest element) and what
  can reach one unseen (`JSON.stringify`, `console`, a native call, an
  export's value or result, a store into an `any` or `unknown` place). An
  operand counts when its type is a produced type, one a produced object may be
  assigned to (every member it requires, other than what every object
  inherits, is one a produced type has), or one the type does not decide
  (erased, generic, indexed). A `const` built of
  literals that the program never lets go of is no parse's result and does not
  count.
- **On native, simdjson's scanner** finds the structure of one-byte ASCII
  text (its C++ runtime linked statically, about +0.6 MB, only into programs
  that parse), and nts's own scan handles non-ASCII text. Today nts's scan
  serves every text.
- **On the JVM,** the same generated parser runs over Java kernels
  (`runtime/jvm/src/nts/rt/NtsJson.java`): `nts_json.c`'s grammar, tape and
  messages, unit for unit. The tape is a `number[]` in the program's own form
  (a bare `double[]`, or an `NtsArrayD` where arrays grow), and each kernel
  takes either. A number is Clinger's exact fast path where it applies, and
  the JDK's correctly rounded `Double.parseDouble` otherwise.
- **On Wasm,** the generated parser reads the text after one copy into a GC
  `i16` array (proposal W8, [JVM and Wasm](jvm-and-wasm.md)).
- **An untyped `JSON.parse`** (`any`, `unknown`) builds a tree from the same
  tape (`hir/lower/json_parse/untyped.rs`): a dictionary for an object, an
  array of erased values for an array, and the scalars as themselves. A heap
  stack holds open containers, and the dictionary keeps JavaScript's key
  order. The program narrows the answer as it does any `unknown`. A reviver
  is refused by name.

`runtime/web-platform` holds a specification-exact JSON parser in TypeScript,
which moves to `runtime/ecmascript` ([builtins](builtins.md#decisions)). A
program can import it as ordinary code, and it is the oracle for the
generated parsers.

## Decisions

- Parsing typed JSON, the errors, key order, a class as `T`, simdjson linked
  statically, nts's own non-ASCII scan, and no depth limit:
  [log](../records/notebooks/decisions-log.md#numbers-and-json-10-22).
- Typed parsing is one boundary decision read by casts, assertions and
  effects; the whole text is checked first; a parse whose objects' key order
  or undeclared keys the program can observe is refused by name until those
  are kept (#1037, 11-26,
  [log](../records/notebooks/decisions-log.md#typed-jsonparse-on-c-and-llvm-11-26)).
- An untyped `JSON.parse` is the compiler's own parser, and the TypeScript JSON
  parser is the test oracle (G9; 10-28,
  [log](../records/notebooks/decisions-log.md#builtins-and-globals-10-28)).

## Rows

### json

- `awfy-json`
- `jetstream-json-parse-inspector`
- `jetstream-json-stringify-inspector`
- `json-build-append`
- `json-build-join`
- `json-parse`
- `json-parse-builtin`
- `json-parse-typed`
- `json-parse-unknown`
- `json-quote`
- `json-scan`
- `json-serialize`
- `json-stringify-builtin`
- `json-stringify-doc`
- `json-stringify-erased`
- `json-stringify-fused`
- `json-stringify-indent`
- `json-stringify-inline`
- `json-stringify-long-string`
- `json-stringify-typed`
