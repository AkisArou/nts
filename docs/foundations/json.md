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
object whose construction leaves its own keys or their order unknown; and

- an entry of a record that is not of the kind the record's type states: a
  `Record<string, number>` is a `Record<string, unknown>` too, and any value is
  written to it through that type;
- a null reference of a type a generic computes from its type parameters, `T[K]`
  or a conditional: `null` and `undefined` are one null pointer and are written
  differently. A type parameter's own is written right, because `string | null`
  and `string | undefined` get a copy each.

## Reading: `JSON.parse`

**`JSON.parse(text)` written into a place of type `T`** is a parser the
compiler generates for `T` (`compiler/core/src/hir/lower/json_parse.rs`). On C,
LLVM and the JVM it is built; on Wasm it is declined by name until its kernels
exist.

- **The place gives the type.** The checker types the call `any`, and
  `json_parse/places.rs` gives it the type of what it is written into, before
  anything lowers: an assertion (`as T`), an annotated variable, a declared
  result (an `async` function's too), an argument, a field, an element. An
  unannotated arrow may take its result type from a function annotation. An
  arrow that returns a parse directly to `Array.map` may take it from the
  element type of the array the map is written into. The
  value must go straight there, through nothing but parentheses, `satisfies`,
  an assertion to `any` or `unknown`, or an arm of `?:`, `||` or `??`. A
  `const` with no type of its own, each of whose uses is written into one same
  object, array or dictionary type, is that type. A generic's
  `return JSON.parse(text)` is typed in each copy, by what `T` is there.
- **What gives no type:** `any`, `unknown`, `object`, `{}`, an operand, a
  member read, a primitive parameter of a library function, a reviver, a `let`
  or an exported name with no type of its own. Such a call builds the untyped
  tree. The global `JSON`'s checked `parse` is meant throughout: a `JSON` the
  program declares is its own.
- **A typed place checks the text.** The annotation is a promise about it, as
  `as T` is, and a text that breaks it is an error where it is parsed, not an
  `undefined` met later.
- **The whole text is checked first.** The runtime's scan
  (`runtime/c/nts_json.c`) validates the complete grammar before any of `T` is
  read, so invalid JSON is always a `SyntaxError`, with V8's message word for
  word. It writes a tape: each value's kind, span, and for a container its
  end and count. Nesting is a heap stack: no depth limit beyond memory.
- **One reader per type**, ordinary HIR over the tape, building the layout
  directly with no intermediate tree. An object reader finds each declared
  key's last value (a duplicate key takes the final value, and only that one
  is checked) and reads the members in declaration order. An unobserved reader
  skips an undeclared value in one step however deep it is. An array reader allocates the
  counted length, and a dictionary's reads each entry. A number is read by the
  runtime's decimal kernel, a string copied once, unescaped where it has an
  escape. A string of a set of literals is compared in the text, and the
  program's own constant is the answer. A union of several JSON kinds is read
  by the value's own kind, and an `any` or `unknown` member is the untyped tree
  of its value. A tuple checks its length and reads each position into the
  tuple's own layout. A union of objects with disjoint literal values for a
  required field reads that field's last occurrence to select the arm before
  reading its members.
- **Recursive types use a heap stack.** A reader validates each container's
  shape, allocates its final layout and queues the stores that fill it. An
  array or dictionary leaves one continuation for its next entry. The reader
  fills children before proceeding to their next sibling, so the machine
  stack does not grow with the text's depth. A type whose reader graph is
  acyclic uses direct readers.
  Recursive aliases through arrays or dictionaries use the same heap stack.
- **A mismatch is a `TypeError` naming the JSON path**:
  `JSON.parse as Row: $.rows[3].id: expected a number, found a string`, or
  `...: missing the property "id"`. Readers never raise: they answer null with
  the message in the parse's failure cell, and the boundary throws in the
  function the program wrote.
- **Admitted types,** at the top and as members: `number`, `string`,
  `boolean`, `null`, literals and enums, plain objects, arrays,
  `Record<string, V>`, fixed-length tuples, optional members, `any`, `unknown`
  and `object`. Unions can use distinct JSON kinds or a required literal
  field to distinguish their object arms. Recursive collection aliases keep
  their declared element and entry types when planning readers. Refused by
  name, except where
  the place holds any value (below): a class, methods and accessors, tuples
  of variable length, an object union without a discriminator, a union of
  two array types, `Map`, `Date`, `bigint` and recursive aliases whose
  collection cycle has no representable layout.
- **Key order and undeclared keys.** An observed object uses its ordinary
  layout while the text's keys fit it. On the first difference the reader
  builds an ordered key record and allocates an extended layout with a slot
  for it. The record holds the actual keys and the values of undeclared keys.
  Declared values stay in their typed slots, which observers read live.
  Optional members and members admitting `undefined` may be absent. A repeated
  key keeps its first position and last value. Array indices come first in
  ascending order. Observers
  use the record where the object has one and the layout otherwise. A computed
  string key can read, replace, add or delete an undeclared property in that
  record. A declared property is accessed through its slot, and a change to
  its presence also updates the record's key order. An unobserved type emits
  no record, layout extension or order check.
- **What lists keys** is own-key reflection (`Object.keys` and its family,
  `Reflect.ownKeys`, `hasOwnProperty`, `for...in`, object spread, `in`, an
  object pattern's rest element, access by an open string key) and what can
  reach one unseen, all the way
  down (`JSON.stringify`, `console`, a native call, an export's value or
  result, a store into an `any` or `unknown` place). An operand counts when its
  type is the parsed type, one a parsed object may be assigned to (every member
  it requires, other than what every object inherits, is one the parsed type
  has), or one the type does not decide (erased, generic). A
  `Record<string, V>` keeps its own keys, so listing one's lists no parsed
  object's, unless the program casts an object to one. A `const` built of
  literals that the program never lets go of is no parse's result and
  does not count.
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
  order. The program narrows the answer as it does any `unknown`. A place whose
  union no reader reads (`Point | Date`, two object types without a
  discriminator) takes the tree too,
  since it holds any value with its tag. A narrowed read of the parsed value
  as a typed array or a bigint raises a `TypeError` naming the union and
  path, because JSON supplies neither representation. The tag is available
  to guards before the read. A dictionary is no other object type,
  and an array of tagged values no `T[]` or tuple: one a parse built, typed or
  not, stops the program by name where it is read as an interface, a class, a
  tuple or an array of another element (`nts_is_table`, `nts_is_tagged_array`),
  whether the program casts it, settles a `Promise<Point>` with it or hands it
  to a `(p: Point) => void`. Preparation puts the test before each such read
  (`hir/json_trees.rs`), in a program that can reach a parse building such a
  value and in no other. A reviver is refused by name.

`runtime/web-platform` holds a specification-exact JSON parser in TypeScript,
which moves to `runtime/ecmascript` ([builtins](builtins.md#decisions)). A
program can import it as ordinary code, and it is the oracle for the
generated parsers.

## Decisions

- Parsing typed JSON, the errors, key order, a class as `T`, simdjson linked
  statically, nts's own non-ASCII scan, and no depth limit:
  [log](../records/notebooks/decisions-log.md#numbers-and-json-10-22).
- Typed parsing is one decision, taken before lowering from the place a call is
  written into. The whole text is checked first. An observable order or
  undeclared key that differs from the layout uses an ordered record. A
  dictionary cast to an interface stops by name.
  [Parse type](../records/notebooks/decisions-log.md#a-parses-type-is-its-places-12-31)
  [Key records](../records/notebooks/decisions-log.md#observed-json-keeps-the-texts-keys-01-01).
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
- `json-parse-recursive-alias`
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
