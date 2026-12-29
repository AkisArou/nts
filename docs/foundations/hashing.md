# Hashing and hash tables

**Status:** steps 1 and 2, and the sparse open-addressed index in step 3,
are built on native. The absolute probe budget, tree fallback, A/B and JVM
work remain open. Keyed, seeded hashing with the table's tree fallback is the
user's decision, adopted once the A/B (step 4) shows its cost; the function is
chosen by the rows below.

`Map`, `Set` and objects used as dictionaries hash their keys. Two things
matter: speed on the short keys real programs use (property names, words,
identifiers), and **hash flooding**. That attack is input whose keys all
collide, making every insert and lookup scan the whole table, so a `Map` or a
`JSON.parse` turns quadratic. Bun once had a 2.5 s `JSON.parse` from it.

## Where nts stands

| | today | problem |
|---|---|---|
| strings, native | the keyed function (below) over the string tag and the UTF-16 code units, cached in the string; a literal's hash is taken on first use under the process key | — |
| numbers, references, symbols, BigInts, booleans, `undefined`, `null` | the keyed function over each domain's tag and payload: canonical number bits, an address, a symbol's creation ordinal (hashed once, at creation), a BigInt's full value in order | — |
| Objective-C keys | the keyed function over the host's own `-hash` | collisions of the host's `-hash` survive any key, since `-isEqual:` decides equality |
| JVM tables | `String.hashCode` times a constant, then a shift (`runtime/jvm/src/nts/rt/NtsTable.java`, `hashString`) | Java's string hash collides trivially (`"Aa"` and `"BB"`), and a mixer cannot separate keys that already collide: **the JVM table can be flooded** |
| Wasm | nothing built; the first implementation's 32-bit FNV-1a is the Binaryen backend's starting evidence | unseeded, and a different definition from native |
| the table | insertion-ordered entries with cached hashes plus a sparse index of entry IDs; growth rebuilds from the cached hashes | a separate tree index supplies the absolute collision bound |

## The design

1. **One exact definition, generated for every backend that owns its
   hashing.** A string's hash is defined over a type tag followed by its UTF-16
   code units, in order, including embedded zeros and lone surrogates, with
   no normalization. A one-byte (Latin-1) string widens its units in
   registers, never into a temporary buffer, so equal strings of either width
   hash alike. The generator stays where it is
   (`compiler/codegen/common/src/string_hash.rs`), with known-answer vectors
   checked on every backend.
2. **A secret key per process,** set before anything is hashed, from the
   environment's secure randomness: the `getrandom` system call on Linux and
   Android (by number, since glibc before 2.25 has no wrapper),
   `arc4random_buf` on Apple's platforms, `BCryptGenRandom` on Windows (loaded
   from the system directory, so no link line names bcrypt), and a build error
   on any other target. The runtime's load-time constructor draws it at
   priority 102, after only the CPU check, and a program's start or a host's
   entry into a library draws it first where the format runs that
   constructor later (item 5). If the
   system refuses, the program says so and stops rather than
   running unkeyed. The key is drawn once and never again, across `fork` too,
   so every hash made under it stays valid; every environment in the process
   shares it. The secret is prepared once (SipHash's initial state,
   rapidhash's mixed seed), so no hash pays for that. `NTS_HASH_KEY`, sixteen
   hexadecimal digits, replaces the draw with that seed's SplitMix64
   expansion: the process is still keyed, by a key its launcher knows. Only
   the count driver (`tooling/bench/count-driver.ts`) sets it, for every
   program `nts-bench --count` counts, so a count does the same probe work
   every run; the gate refuses it from a caller, and timed runs never see
   one.
3. **The function:** both candidates are measured on our rows, then one is
   chosen.
   - **rapidhash v3 with randomized secret constants:** the fastest published
     short-key hash, and what V8 (node) and JavaScriptCore (Bun) use now.
     Randomizing only its seed is not enough: the secrets must be random too
     (node's July 2025 security release). Every secret word the function
     reads comes from the process key: v3 reads eight, and its repository's
     `make_secret` fills four, so that helper is not used.
   - **SipHash-1-3:** the better-established keyed hash (Rust, CPython),
     slower on short uncached keys.

   The table fallback below bounds the worst case whichever is chosen. That
   turns the choice into mainly a speed question, so the faster one wins
   unless the rows show no difference. Both are measured with random secrets,
   the widening reads and the fallback switched on.
4. **The table uses a sparse index.** The ordered columns hold the keys,
   optional values and full cached hashes. The index holds entry positions
   plus one, with zero for empty and the ID type's maximum for deleted.
   The occupancy includes deleted slots. It is at most one eighth with
   16-bit IDs and one quarter once the entry capacity needs 32-bit IDs.
   Both widths allocate the same index bytes per reserved entry. A probe
   checks the full cached hash before comparing a key. Tiny-table reads
   without an insertion slot compare the existing hash column as one
   fixed-size group using one AVX2 vector or two SSE2 or NEON vectors when
   available. The scalar path compares the same column. The probe selects the
   index width once. On an insertion probe, finding a tombstone records its
   slot and continues looking for the key.

   A paired read and write passes one opaque 64-bit token for the same table
   and key. Its high word holds the table generation. Its low word is the
   entry position for a hit or the complemented insertion slot for a miss.
   A current hit reads or writes the entry column directly. Insertion,
   deletion, clear and an index rebuild, including growth or a width change,
   advance the generation. Any operation that renumbers entries must also
   advance it and preserve the cursors' logical positions. Stale tokens
   fall back to ordinary lookup. [Native index comparison](../records/native-table-index.md)

   **The tree fallback bounds the worst case.** It counts probes. Past a budget set from
   normal probe-length measurements, that table's index switches to a
   balanced tree over the actual keys. Iteration order is unaffected, since
   entries stay in their ordered arrays. Lookups are then O(log n) however the
   keys collide. Java's HashMap does the same per bucket; nts does it per
   table. The tree orders real keys (code units, numbers, identity tokens),
   never hashes.
   - The bound covers every operation: hits, misses, insertions, deletions
     and growth. Growth never rehashes repeatedly before the switch, and a
     switched table stays switched.
   - The order is total and agrees with `SameValueZero`. Kinds come first,
     then numbers by value (one NaN, one zero), strings by code units, BigInts
     by value, and references by identity token.
   - Comparing two strings costs their common prefix, so a lookup costs one
     hash plus O(log n) comparisons of that length. The switch runs once per
     table, so the bound is amortized.
5. **Static-string hashes are computed lazily, into one table beside the
   strings:** the first use of a literal as a key hashes it and caches the
   result. A compile-time digest keyed at run time is not safe: every
   collision of the unkeyed digest survives any key.
   - Every static string (`NTS_STRING_STATIC`: a compiled literal or one of
     the runtime's own) is constant data, so the C compiler and LLVM fold
     work over its text. Its hash word holds its index into the
     static-string hash table: one zeroed `.bss` word per static string.
   - The table's first `NTS_RUNTIME_STATIC_STRINGS` words are the runtime's
     own static strings (its one-unit strings by unit, then the empty and
     the refused string); a program's literals follow, in the order it emits
     them. One Rust constant (`layout::RUNTIME_STATIC_STRINGS`) says where
     both emitters start, and the C header's must equal it.
   - The runtime starts with a table of its own words alone. A product
     establishes its hash state, the process key and its literal table
     together, through its one start (`__nts_product_start`), before any of
     its code runs. The start calls the runtime (`nts_program_start`), which
     draws the key unless the runtime's constructor (102) already has, then
     installs the product's table with its literals' words too, or keeps the
     runtime's own when the product has no literals, and makes the product
     ready last, with a release store (`nts_product_state`: unstarted,
     starting, ready). The runtime does this once per process however many
     threads call at once: the platform's own once (`pthread_once`,
     `InitOnceExecuteOnce`) runs it on the first, and every other waits for
     it and never installs a second time; the start claims the starting
     state, so one that ran twice would stop by name. The key's
     draw is its own once, since the runtime's constructor and a callback's
     entry draw it too. A program with literals starts from its first
     constructor, at priority 103, before every other constructor of its
     own; one without lists no start. A library that calls a runtime helper
     (`hir::runtime::uses_runtime_helper`) has a start, and so does one with
     literals: its consumer can call an export from a constructor of its
     own, before any of the library's or the runtime's, and from any thread,
     so every function such a library exports, its evaluation at load
     included, enters through the product's entry: an acquire load of the
     runtime's product state and a branch predicted ready, and the start when
     it is not. A thread that finds it ready reads the whole state. Every hash
     is taken inside a runtime helper, so a library that calls none hashes
     nothing; it has no start and no entry, names nothing of the runtime,
     and links without it. A callback or class method a host can call exists
     only after its product's start has run; its entry (`nts_callback_enter`)
     draws the key unless it is drawn, which is the whole state of a program
     without literals. A program's own functions, entered only after load,
     pay for no entry, and no hash asks whether the key is drawn. The start
     draws the key rather than trust the priority because a priority orders
     constructors only as far as the object format keeps it: across a whole
     link on ELF and COFF, only within one object on Mach-O, where a
     consumer's link can place the runtime's object after the product's.
     A runtime serves one product, so a start that offers a different table
     from the one installed is refused; each product links its own runtime,
     with hidden symbols, so two addons in one process each keep their own.
   - An index rather than a pointer to the word: a pointer costs every
     literal a load-time relocation and eight bytes of relocated data, where
     the index costs neither. One table for every static string rather than
     a second place for the runtime's own: the lookup then asks no flag to
     choose between the two.
   - A word starts at zero; every string hash has its top bit set, so zero
     means not yet hashed. The first hash stores the word and never writes
     the string. A literal shared between threads needs nothing more,
     because:
     - the key is fixed before any program code runs;
     - so every writer stores identical bits;
     - and every read and write of a hash word is an atomic access (relaxed:
       `nts_hash_word_load` and `nts_hash_word_store`, which `nts_str_word`
       and `nts_str_set_word` use for a dynamic string's own word), so the
       race is well-defined and costs a plain load or store.
   - A kept hash is bound to the runtime that kept it: to its key, and for a
     static string to its table, in which another product's index names
     another literal. So a string another runtime made never reaches this
     runtime's hash path: each nts library carries its own runtime, and an
     export adopts a string another library's runtime made, copying it into
     its own ([native targets](../targets/native.md), `nts_string_adopt`).
     The check is at that boundary, inline in the export and with no call for
     its own runtime's string, rather than in every hash.
   - The kept hash is read inline wherever a key is looked up; computing a
     first hash is a call (`nts_hash_string_first`), so that the inliner's
     decision does not turn on the hash function's size.
6. **Numbers, references and BigInts are keyed too,** each in its own type
   domain: the message is the value's tag, then its payload as 16-bit units,
   low unit first. A BigInt hashes its full value in order, not its halves
   XORed. Every reference (object, function, handle) is one identity domain
   hashed by its address; a symbol hashes its creation ordinal. Because each
   domain carries its tag, a typed table's hash for a key is the erased
   table's, and a table that widens keeps every hash.
   Number canonicalization stays: `-0` equals `+0`, every NaN is one key, and
   a number stored as an integer hashes as the same number stored as a double.
   No key path is unkeyed: integer keys, strings that look like array indices
   and literal hashes all use the keyed definition. V8 hashed array-index
   strings without a key until node's March 2026 security release
   ([CVE-2026-21717](https://nodejs.org/en/blog/vulnerability/march-2026-hashdos)).

## Build order

| step | work | rows and tests |
|---|---|---|
| 1 | the definition and generator, with known-answer vectors on C, LLVM and Wasm; both functions behind one switch for the A/B | equal strings of both widths hash alike; lone surrogates; embedded zeros |
| 2 | the process key; lazy literal hashes; BigInt hashed in order | startup cost; first use of a literal |
| 3 | the sparse index, probe budget and tree fallback | an adversarial-keys row (all colliding) must stay O(n log n); `map-and-set`, `str-map-keys` and the word counts must not regress |
| 4 | the A/B, then the choice | cold, cached and fresh-equal keys; both widths; failed lookups; deletions; the JSON rows; binary size |
| 5 | JVM: the same table protection over `String` keys | waits for the JVM phase; recorded as a known weakness until then |

## Evidence

The design follows an outside research review, with sources, SMHasher3
results and published speed figures. Its claims about nts's code were checked
against the code.

## Decisions

- String hashing takes a random seed per process, against hash flooding.
- Map and Set tables compact deleted entries, with a list of live cursors so
  that iteration stays correct.

Both are in the [log](../records/notebooks/decisions-log.md#objects-10-22).

- **Native symbols cache a creation hash.** The shared key mixer hashes the
  symbol's creation ordinal in the symbol domain. Typed and mixed tables
  read the cached value and compare keys by cell identity. Probe placement
  is deterministic for a given symbol creation sequence and hash key. Native
  count runs use a fixed process key when keyed hashing is enabled.
  [Decision log](../records/notebooks/decisions-log.md#cache-native-symbol-hashes-at-creation-12-14).

- **One keyed definition, a process key and lazy literal hashes.** Every
  table hash is the keyed function over a domain tag and payload units under
  one process key, drawn before any program code runs; a missing source
  stops the program. A static string's hash is written lazily by relaxed
  atomic stores of identical bits, so a shared literal needs no per-thread
  metadata. Every static string stays constant and indexes a word of one
  static-string hash table, the runtime's own at its head: writable literals
  stopped the C compiler and LLVM folding work over their text, a pointer to
  the word would cost a relocation per literal, and a second place for the
  runtime's own strings cost every literal-key lookup a flag test. Objects
  take no identity token: no header word is
  free, and a keyed address is unpredictable without the key. rapidhash v3
  is the default candidate until step 4.
  [Decision log](../records/notebooks/decisions-log.md#one-keyed-hash-and-lazy-literal-hashes-12-19).

- **Keyed, seeded hashing with the tree fallback** is adopted once its pending
  A/B shows the cost; on the JVM, J2 of
  [the JVM and Wasm](jvm-and-wasm.md#proposed-decisions) (X-4; 10-28,
  [log](../records/notebooks/decisions-log.md#debugging-security-and-versioning-10-28)).

- **The native index keeps narrow entry IDs sparse.** The full hashes live
  with the ordered entries. Growth picks the ID width from entry capacity
  and caches no new key hashes. A bounded scan of the existing hashes serves
  tiny-table reads that need no insertion slot.
  [Decision log](../records/notebooks/decisions-log.md#sparse-native-table-index-12-28).

## Rows

### hashing

- `jetstream-hash-map`
- `map-and-set`
- `map-entries-top-k`
- `map-from-pairs`
- `map-literal-keys`
- `map-word-counts`
- `record-word-counts`
- `set-operations`
- `str-map-keys`
- `symbol-keyed-map`
- `symbol-keys`
