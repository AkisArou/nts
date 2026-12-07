# RFC: C interoperability through generated types

- **Status:** Draft for discussion; not an accepted replacement.
- **Date:** 2026-12-07.
- **Proposed successor to:** `docs/targets/calling-c.md`.
- **Scope:** Header-derived C bindings, their public TypeScript API, and execution under nts and Node.js.
- **Baseline:** The existing Calling C design at commit `8a7ae08b7f7bfdbf674dc86d116ccd16cc716b39`, together with the scalar-number design.

All new APIs below are proposed. This document distinguishes the target design from functionality already implemented in nts.

## 1. Summary

A program calls a C library through a generated `c:` module. The module preserves the library's functions, parameters, return codes and cleanup protocol, while presenting native storage through TypeScript values.

The public vocabulary is organized around the type being used:

```ts
import { c_int, c_double } from "@nts/scalars";
import { Point, point_translate } from "c:geometry";

const point = new Point({ x: 10, y: 20 });
point_translate(point, 5, 10);

const count = c_int.ref();
const points = new Point.Array(100);
const result = Point.ptr.ref();

const integer = c_int(42);
const real = c_double(3.14);
```

Generated functions accept eligible TypeScript callbacks directly. The binding derives their native signatures and manages callback bridges. Applications do not register callbacks with an FFI library or repeat their ABI declarations.

The same source has two implementations: nts lowers it to native operations; Node executes generated JavaScript backed by `node:ffi` and generated C adapters. Numeric conversions remain the primitive-valued operations defined by `@nts/scalars`.

The generator handles ABI mechanics. The program or a refined API retains C's obligations where headers provide no ownership or lifetime contract.

## 2. Motivation and goals

The existing design already establishes the right foundation: bind C as declared, use real native storage, check scalar boundaries, and preserve the library's ownership and error conventions. This RFC changes how those capabilities are presented and makes the Node implementation part of the target architecture. [R1], [R2]

The goals are:

1. Make a type the place to discover its conversions, storage constructors and layout.
2. Derive signatures, layouts and callback adaptation from declarations already available to the generator.
3. Keep ordinary interop code independent of `node:ffi`'s registration and signature vocabulary.
4. Preserve JavaScript numeric semantics and nts's existing scalar proof rules.
5. Run the same accepted program under nts and Node, with explicit build support where necessary.
6. Preserve the current memory, nullability and error guarantees while changing the surface API.

This proposal does not infer a safe resource API from an unannotated header. It does not infer which function frees an allocation, whether a callback is retained, or which count describes a pointer. A refined TypeScript package or typed C adapter can implement those protocols once for a library. Plain-C generation continues to require no handwritten file of ownership facts. [R1], [R2]

## 3. Relationship to the current design

Some entries below replace decided but unimplemented APIs, rather than shipped behavior.

| Area | Existing Calling C design | Proposed design |
|---|---|---|
| Struct allocation | `new Point(...)` | Retained |
| Scalar out-parameter | `new Ref(c_int, 0)` | `c_int.ref(0)` |
| Pointer out-parameter | A `Ref` containing a pointer | `Point.ptr.ref()` |
| Native array | `new CArray(Point, n)` | `new Point.Array(n)` |
| Pointer array | A `CArray` of pointer values | `new Point.ptr.Array(n)` |
| Layout | `sizeof<T>()` and generated layout knowledge | `T.sizeof`, `T.alignof`, record offsets |
| Checked numeric conversion | Planned `Uint16(x)` | Same operation; C kinds use `c_int(x)`, `c_double(x)`, etc. |
| Callback argument | Non-capturing function; nts emits a bridge | Same source, with automatic adaptation under Node too |
| Native data pointer | Compiler-supported `p.field` / `p[i]` | Proposed branded address plus explicit typed views |
| Node implementation | Deferred reference implementation | A supported execution path in the target design |
| Ownership, cleanup and errors | C's protocol remains explicit | Retained |

The pointer representation is a substantive proposal, not merely a rename; section 6 defines its consequences. Taking a field's address remains a required low-level capability, with its final public spelling open.

If adopted, the new constructors replace the old constructor vocabulary. Migration updates bindings, generators, runtime code, examples and tests together; compatibility aliases are not part of the final API.

## 4. The generated binding

The header remains the source of the C declaration. A binding is generated per target, and its signatures and layouts are checked against the real header by the existing witness. The declaration, not a call site's values, determines an ordinary function's ABI. [R1], [R3]

A binding build produces:

- TypeScript declarations for functions, records, opaque types, constants and globals.
- Runtime descriptors and a JavaScript implementation for Node.
- Machine-readable ABI information derived from the same declarations.
- C adapters for operations the selected runtime cannot express directly.

This generated ABI information is a build artifact, not an additional handwritten contract about ownership.

Generated bindings preserve C spelling even when two scalar names are equivalent TypeScript types. `int64_t` and `long long`, for example, must not become interchangeable C declarations merely because their values have the same width. Sizes, alignment, signedness, calling conventions and record offsets come from the selected target. Multi-target proofs must hold on every selected target. [R3], [R4]

An unsupported declaration is rejected by name with its reason. The generator must not substitute a similar-looking ABI.

## 5. Scalar kinds are callable descriptors

`@nts/scalars` supplies the numeric vocabulary and operations. A scalar kind is both a TypeScript type and a runtime value:

```ts
import { c_int, c_size_t, c_double, Uint16 } from "@nts/scalars";

const fd: c_int = c_int(input);
const limit = Uint16(65535);
const count = c_int.ref();
const size = c_size_t.ref(0n);
const seconds = c_double.ref(0);

c_int.MIN;
c_int.MAX;
c_int.sizeof;
c_int.alignof;
```

`c_int(x)` is the scalar plan's explicit checked conversion. It returns a primitive `number`; it does not allocate an FFI argument wrapper. Kinds carried as `bigint` retain that carrier. An invalid numeric conversion throws `RangeError`; other conversion and rounding behavior follows the scalar specification. There is no separate `.arg()` operation. [R4], [R5]

A fixed-signature function still accepts a value nts already proves to fit. `c_int(...)` is not required around every literal or proven expression.

The scalar rules apply to reference initializers, `.value` assignments, record fields and native array elements:

- nts proves a store locally or rejects it at build time.
- `as` has no runtime effect and must be proved.
- Plain arithmetic keeps JavaScript's result.
- A float slot requires an exactly representable value or an explicit rounding operation.
- An observable integer storage slot cannot silently turn `-0` into `0`.
- JavaScript typed arrays retain their own wrapping and rounding behavior.

These are existing scalar decisions, not a second numeric analysis. Constructors and generated accessors implement the storage operations under Node; they must not silently wrap an invalid strict store through a `DataView` setter. Stock TypeScript alone does not enforce nts's range proofs. The parity requirement applies to programs accepted by nts; Node's library validation does not replace that static check. [R4], [R5]

The current scalar declarations are largely type-only, and callable conversions remain planned. Implementing this RFC therefore depends on the scalar runtime and the decided C-name vocabulary. [R3], [R4], [R6]

## 6. Native storage

### 6.1 Constructors and pointer depth

| Expression | Meaning |
|---|---|
| `c_int.ref()` | One mutable C `int`, initially zero |
| `c_int.ref(42)` | One mutable C `int`, initialized to 42 |
| `new c_int.Array(n)` | `n` contiguous native integers |
| `c_char.ptr.ref()` | One `char *` slot, initially `null`; pass it to `char **` |
| `new c_char.ptr.Array(n)` | `n` pointer slots |
| `new Point(init)` | One complete native record |
| `new Point.Array(n)` | `n` contiguous records |
| `new Point.Array([{ x: 1, y: 2 }])` | A native array initialized from its elements |
| `Point.ptr.ref()` | One `Point *` slot; pass it to `Point **` |
| `Point.view(pointer)` | Borrowed view of one existing record |
| `Point.Array.view(pointer, n)` | Borrowed view of an existing record array |

The `.ptr` property describes a pointer type; it does not dereference memory. A factory result may still be described by a generic type such as `Ref<T>` in declarations, but construction is through its kind.

Owned storage has a stable, correctly aligned address. Passing it to a pointer parameter borrows that address; passing a record to a by-value parameter copies the record. The generated formal parameter decides which operation occurs.

`Point.sizeof` and `Point.alignof` are byte counts. `Point.offsets.x` is the byte offset of an addressable field. Bit-fields require bit-layout information and do not acquire an address merely by appearing in layout metadata.

Counts remain explicit. No arbitrary `T *` parameter becomes an inferred array, and passing an array does not remove a separate C count parameter.

### 6.2 Records and initialization

Generated record classes remain branded classes whose instances contain native storage. Fields are own enumerable properties backed by that storage. Nested records and inline arrays are stable views into their parent; they retain their root and cannot be replaced by ordinary assignment. Whole-record copying remains an explicit operation. Copying a library state object is valid only when the C API permits it. [R1]

Default initialization must produce valid values: numeric zero and nullable pointer `null`, where legal. A field whose type excludes its default requires an initializer. An array whose element has no valid default requires initial elements rather than `.Array(n)`. For a union, initialization validates the selected member. Allocation must never expose uninitialized bytes as a trusted scalar, enum or non-null pointer. Zero initialization does not perform a library's initialization protocol.

An incomplete type such as `sqlite3` exposes a pointee descriptor and `.ptr` operations, but no record constructor, field access, record array or pointee size:

```ts
const output = Sqlite3.ptr.ref(); // sqlite3 * storage, passed as sqlite3 **
```

### 6.3 Addresses and views

This draft proposes `Ptr<T>` and `ConstPtr<T>` as branded `bigint` addresses. Null pointers are exposed as `null`; zero addresses are normalized at the boundary. An address alone neither owns nor retains storage, and arbitrary integer-to-pointer conversion belongs to the explicit low-level API.

Consequently, a pointer is not a record object:

```ts
const pointer = point.pointer;
const view = Point.view(pointer);
view.x = 12;
```

This replaces compiler-only pointer property access with operations the Node implementation can execute. A const pointer produces a read-only view. Function pointers remain separately typed, callable `CFunction<F>` values.

Reading `.pointer` starts the same borrow as lending the object to C: its owner is retained through the declaring block, or the statement for a temporary. This makes the example valid even if `point` has no later direct use. Returning or storing the address does not retain its owner beyond that scope.

Borrowed views alias their source. Nested and array-element views retain their known owner; a view made from a naked address cannot discover one. It does not free C memory or remain valid after the library releases it.

Native arrays have fixed lengths and checked indexing. Construction checks lengths and allocation-size overflow. View construction checks the declared extent and alignment where possible, but cannot prove that an arbitrary address names accessible, live memory.

### 6.4 Lifetime rules

The existing lifetime protections carry forward: a call retains its borrowed objects while running; owned values lent to C remain alive through their specified block lifetime; nested views retain their roots; and pointers stored from owned objects into owned native storage retain those objects. A native write to a pointer field acquires no managed reference and releases no existing one. That bookkeeping belongs to the owning allocation independently of the current pointer bytes. Record copies and overlapping union fields must preserve it. [R1], [R2]

Only owned native storage, or a view with a known owned root, can retain a managed object stored into a pointer slot. A view over C-owned memory must refuse such a store, preserving the existing rule for stores through a `Ptr`. Raw C pointers can still be stored according to C's lifetime contract.

If C retains an address beyond the call, the program or refined API retains the owner until C finishes. A raw `.pointer` value is not a root. The current permanent restriction remains: once a buffer is lent to C, it cannot subsequently be detached or transferred. Resizing must not move its bytes or invalidate an outstanding native use, and storage cannot be freed while C still needs it.

These requirements apply under Node too. Holding a JavaScript reference is insufficient to prevent another alias from invalidating its backing buffer. The implementation must provide enforceable stable storage or reject that borrowing mode; silent copying is not an equivalent replacement where C writes through or retains the address.

## 7. Callbacks

The generated binding accepts a function directly:

```ts
import type { c_int } from "@nts/scalars";
import type { Ptr } from "c:types";
import { UvWrite, uv_write } from "c:uv";

function onWritten(request: Ptr<UvWrite> | null, status: c_int): void {
    // Look up operation state and finish the write.
}

uv_write(request, stream, buffer, 1, onWritten);
```

The callback's C declaration provides its signature. Under Node, the generated implementation creates and caches the native callback bridge. Under nts, a statically known eligible function can use an emitted native bridge. Application code does not call `registerCallback`, `unregisterCallback`, or repeat a signature object.

The baseline accepts non-capturing functions: functions without a per-invocation lexical environment. Access to environment-local module state is permitted. A bridge is associated with its function, signature, calling convention and execution environment; it and its function remain strongly retained while native code may call it.

Initially, eligible bridges may live for the binding's execution environment. Teardown must stop native callers before destroying bridges or unloading code. A short-lived library scope cannot invalidate callbacks still held by C. Non-capturing functions remove the need to retain arbitrary closure instances, not the need to manage bridge lifetime.

Callbacks execute on the owning thread during an allowed C call or host dispatch. They do not return promises. A foreign-thread callback requires an appropriate native adapter; asynchronously scheduling a callback cannot substitute for a synchronous C return value. Signal and exit handlers retain the current restrictions. An exception escaping a callback is reported and terminates the process; a recoverable error must be caught and translated according to the particular C API. [R1]

Capturing callbacks require an explicit lifetime contract, supplied by a refined API or a binding with authoritative metadata. Automatic release at the end of the initiating call is insufficient for retained callbacks. The plain-header path does not infer that contract.

The build must validate callback eligibility for both execution paths. Runtime inspection of an arbitrary JavaScript function cannot establish that it has no lexical captures.

## 8. Variadic calls

The public form reuses scalar conversions:

```ts
printf("Integer: %d, double: %.2f\n", c_int(42), c_double(3.14));
```

Every variadic argument needs a known native kind. A primitive numeric value does not identify one: after TypeScript erasure, both `c_int(42)` and `c_double(42)` are the number `42`. A generic Node wrapper cannot recover their different origins. The implementation must never infer an ABI kind from integrality or magnitude.

A complete signature therefore comes from one of three places:

1. A statically checked literal format supported by the header's `format` attribute.
2. Written C kinds preserved by compilation or a documented Node build transform.
3. A typed C adapter supplied by the program or a refined binding.

Formats must be checked against the arguments, including widths, precision arguments and length modifiers. Unsupported formats are rejected. The existing refusal of dynamic formats and `va_list` parameters remains. Option-dependent functions such as `curl_easy_setopt` use a refined API or typed adapters; the generator does not invent an option schema from the prototype. [R1], [R3]

The native call must also use the variadic ABI, including C's default promotions: `float` promotes to `double`, and integer promotions choose `int` where it represents the source type, otherwise `unsigned int`. Supplying the right values through an ordinary fixed-signature FFI declaration is not sufficient. libffi explicitly distinguishes variadic preparation from fixed-signature preparation. [R8]

For Node, the baseline is a generated C function with a fixed signature:

```c
/* Internal generated adapter; not an application-facing API. */
int nts_printf_int_double(const char *format, int i, double d) {
    return printf(format, i, d);
}
```

The public wrapper routes the checked call to this adapter. The C compiler emits the variadic call. Parsing the format supplies type information; it does not remove the need for ABI adaptation. A future runtime with verified variadic support may use a different implementation without changing source.

Arbitrary dynamic variadics with explicit runtime type descriptors remain a possible extension. This RFC does not introduce boxed scalar arguments or a second `.arg()` vocabulary to support them.

## 9. Two execution paths

| Responsibility | nts | Node |
|---|---|---|
| Scalar proof | Existing numeric engine | Enforced by the nts check/build workflow |
| Explicit scalar operation | Intrinsic or equivalent lowering | `@nts/scalars` implementation |
| Native record and array | Native storage and typed access | Generated accessors over suitable stable storage |
| Fixed-signature call | Direct native call where supported | Generated wrapper using `node:ffi` |
| Eligible callback | Emitted native bridge | Internally registered bridge |
| Unsupported direct ABI feature | Verified native lowering or C adapter | Generated C adapter |
| Layout verification | Header witness | Same checked target description and witness |

The Node reference examined for this RFC is v26.14.0. Its FFI API is experimental; signature objects describe fixed argument and return types. Its callback contract requires same-thread invocation without escaping exceptions or promise results. Its raw pointer helpers do not establish ownership. These are implementation constraints, not APIs applications must learn. [R7]

Generated adapters cover records by value, variadic calls, calling conventions or other cases the selected backend cannot represent, and immediate capture of native error state where needed. A shim must itself have an expressible ABI and be checked against the header.

“Same source” does not mean that stock Node type stripping alone resolves `c:` imports or preserves erased variadic kinds. The supported Node build must provide module resolution, generated artifacts and transformations needed for static kinds, callback eligibility and block-lifetime retention. The exact packaging and command are open; the requirement is explicit.

There is no blanket performance claim. nts should eliminate descriptor dispatch and unnecessary storage wrappers for statically known operations. Node pays its implementation's call and accessor costs. Measurements must distinguish these paths.

## 10. C contracts carried forward

This RFC changes the interface without discarding the remaining Calling C rules. [R1], [R3]

| Topic | Contract |
|---|---|
| Nullability | Pointers and handles are nullable unless the declaration supplies a non-null contract; unexpected NULL at such a boundary is checked. |
| Mutable native memory | A C call invalidates facts about memory C can reach; stale TypeScript narrowing must not justify an unchecked access. |
| Strings | Implicit string conversion is valid for the call. Retained strings need explicitly owned C storage. Embedded NUL and encoding behavior remain defined. |
| Byte buffers | The current trailing-zero guarantee needs an explicit implementation under Node; a generic typed array does not supply it. Preserve it or approve a documented replacement before adoption. |
| Native results | Returned pointers remain C's memory. Copying creates owned values; borrowed views preserve the original lifetime obligation. |
| Errors | Return codes remain values. `errno` and platform error state are captured immediately where required; cleanup follows the library's protocol. |
| Context values | Existing checked `Handle` tokens remain available when a C callback has a context parameter; a token is not a dereferenceable address. |
| Records | Unions, bit-fields, flexible members, const fields and explicit copy operations remain supported goals, checked per ABI. |
| Other declarations | Constants, globals, supported macros and `static inline` functions retain generated bindings or C shims. |
| Exceptional control flow | `longjmp` must be contained by a C adapter; functions that return twice retain their existing restrictions. |

Removing ordinary `addrOf` usage does not remove the ability to pass a field or array element's address. The final low-level API must preserve alignment and lifetime restrictions. Copying, C string allocation, pointer casts and native error helpers remain necessary capabilities.

## 11. Worked example: an allocated C result

`uv_cpu_info` returns a native array through a pointer out-parameter and a count through an integer out-parameter. The corresponding release function remains explicit. [R9]

```ts
import { c_int } from "@nts/scalars";
import { UvCpuInfo, uv_cpu_info, uv_free_cpu_info } from "c:uv";

const infos = UvCpuInfo.ptr.ref();
const count = c_int.ref();
const status = uv_cpu_info(infos, count);

if (status !== 0) {
    throw new Error(`uv_cpu_info failed: ${status}`);
}

const pointer = infos.value;
const length = count.value;

if (pointer !== null) {
    try {
        const cpus = UvCpuInfo.Array.view(pointer, length);
        for (const cpu of cpus) {
            console.log(cpu.speed);
        }
    } finally {
        uv_free_cpu_info(pointer, length);
    }
}
```

The reference cells own their slots. The array view borrows the result. It becomes invalid when the library frees the allocation. The generator derives the types; the program knows which function releases the result.

## 12. Worked pattern: asynchronous writes

For `uv_write`, retaining the callback is only one part of correctness. libuv requires payload memory to remain valid through completion and prohibits reusing an outstanding request. [R10]

A refined TypeScript wrapper can keep operation state in an environment-local map:

```ts
interface PendingWrite {
    request: UvWrite;
    stream: UvStream;
    buffer: UvBuf;
    bytes: Uint8Array;
    complete: (status: c_int) => void;
}

const pendingWrites = new Map<Ptr<UvWrite>, PendingWrite>();

function onWritten(request: Ptr<UvWrite> | null, status: c_int): void {
    if (request === null) throw new Error("Missing write request");

    const state = pendingWrites.get(request);
    if (state === undefined) throw new Error("Unknown write request");

    try {
        state.complete(status);
    } finally {
        if (pendingWrites.get(request) === state) {
            pendingWrites.delete(request);
        }
    }
}
```

This is a lifetime pattern, not a complete `node:net` implementation. The wrapper must:

1. Allocate and validate the request, descriptor and stable payload storage.
2. Install state before entering C, accounting for reentrancy.
3. Call `uv_write(..., onWritten)` with automatic callback adaptation.
4. Remove state on immediate submission failure, when no completion is pending.
5. Retain the state and backing storage through callback completion on success.

The generated call must not throw an ordinary marshalling exception after a successful submission and thereby invite premature cleanup. Validation and fallible preparation occur before submission; accepted-operation state remains retained if a later failure is possible.

Keeping `bytes` in the map prevents collection, not detachment or unsafe reuse. The storage contract in section 6 must also be enforced. The callback may access the module map without being a capturing closure; any user closure stored in `complete` stays an ordinary managed value and is never handed directly to C.

The identity check preserves a new operation if completion code reuses the request. The recovered state and native owners must remain rooted through the callback bridge's return, including after removal from the map; the compiler/runtime must enforce that lifetime rather than rely on apparent lexical scope alone.

## 13. Implementation and acceptance

The build order is separate from the final scope:

1. Implement the required scalar values and conversion semantics; reuse canonical scalar kinds and target ABI data.
2. Implement descriptor storage factories and generated record classes, including pointer depth, initialization, views and lifetimes.
3. Generate Node implementations and C adapters from the same checked binding description; establish module resolution and versioned artifacts.
4. Add automatic callback bridges and correct variadic lowering, with explicit refusals for unsupported cases.
5. Convert generators, bindings, examples and runtime consumers; replace superseded constructor forms together.
6. Promote this RFC into the specification only after its guarantees and remaining API decisions are resolved.

Acceptance requires:

- The existing witness and repository gate, including ABI/layout checks across supported targets.
- nts-versus-Node tests for accepted programs: scalar results, errors, records, arrays, out-parameters, copying and aliasing.
- Lifetime tests for nested owners, stored references, asynchronous completion, failed submission, cancellation and environment teardown.
- Callback tests for repeated adaptation, distinct signatures, reentrancy, wrong-thread entry and escaping exceptions.
- Variadic probes that exercise promotions and platform calling conventions, especially mixed integer/floating arguments.
- The checking build and native instrumentation where applicable; output agreement alone cannot establish memory safety.

Performance claims require measurements against equivalent direct C and existing bindings. A passing Node comparison does not independently validate layouts when both paths share generated metadata; the header witness remains essential.

## 14. Alternatives and costs

**Expose `node:ffi` directly for all bindings.** Useful for dynamic FFI, but requires users to repeat signatures and callback registration already derivable from headers. It remains a low-level facility.

**Keep separate `Ref` and `CArray` constructors.** Viable, but adds a second place to name the same native type. Type factories make allocation and layout discoverable together.

**Return boxed values from `c_int(x)`.** Preserves runtime variadic tags but changes scalar arithmetic, identity and the agreed primitive-value model. Rejected.

**Generate a resource-managing API from headers alone.** Requires facts many headers do not contain. Refined APIs remain separate code.

The proposal costs runtime descriptor implementations, Node packaging, additional generated C artifacts and a migration of pointer dereferences to views. `.ptr` also needs careful documentation for opaque types and multiple indirections. These costs should be judged against the simpler ordinary call surface and the shared execution contract.

## 15. Open decisions before adoption

1. **Pointer representation:** accept branded addresses plus views, or specify an equally portable object representation. This draft uses the former consistently.
2. **Node delivery:** package layout, `c:` resolution, minimum supported Node version, and how the build preserves erased kinds, validates callback eligibility and retains lexical borrows.
3. **Storage guarantees:** the mechanism for stable aligned allocation, detachment protection, explicit disposal and outstanding borrows on Node.
4. **Low-level spelling:** field/element references, copying, const pointer descriptors and any typed view of a scalar address.
5. **Advanced callbacks:** explicit capture lifetimes and foreign-thread adapters, without weakening the baseline contract.
6. **Dynamic variadics:** whether to add runtime descriptors later; typed shims are sufficient for the baseline.
7. **Packaging of native factories:** keep ordinary scalar arithmetic portable while native storage uses the selected backend; define descriptor identity for scalar aliases without losing C spelling.
8. **String and buffer guarantees:** implement the current trailing-zero contract under Node or explicitly adopt an alternative, without confusing a byte span with a C string.

These decisions do not change the central proposal: generated types expose storage and numeric operations; generated bindings adapt calls and callbacks; C's ownership protocols remain explicit.

## References

Repository sources describe the existing or decided design. External documentation supports specific runtime constraints; proposed APIs in this RFC are not claims about current Node or nts functionality.

- [R1 — Calling C, baseline][R1].
- [R2 — Record 0361: Calling C from a header][R2].
- [R3 — C headers][R3].
- [R4 — Numbers][R4].
- [R5 — Scalar numbers: the plan][R5].
- [R6 — Current scalar declarations][R6].
- [R7 — Node.js FFI documentation][R7], examined as v26.14.0 on 2026-12-07; version-sensitive.
- [R8 — libffi documentation: The Basics][R8], including `ffi_prep_cif_var` and argument promotions.
- [R9 — libuv miscellaneous utilities][R9], `uv_cpu_info` and `uv_free_cpu_info`.
- [R10 — libuv stream API][R10], `uv_write` and request/buffer lifetime.

[R1]: https://github.com/AkisArou/nts/blob/8a7ae08b7f7bfdbf674dc86d116ccd16cc716b39/docs/targets/calling-c.md
[R2]: https://github.com/AkisArou/nts/blob/8a7ae08b7f7bfdbf674dc86d116ccd16cc716b39/docs/records/0361-calling-c-from-a-header.md
[R3]: https://github.com/AkisArou/nts/blob/8a7ae08b7f7bfdbf674dc86d116ccd16cc716b39/docs/targets/c-headers.md
[R4]: https://github.com/AkisArou/nts/blob/main/docs/language/numbers.md
[R5]: https://github.com/AkisArou/nts/blob/main/docs/records/notebooks/scalar-numbers.md
[R6]: https://github.com/AkisArou/nts/blob/main/runtime/native/scalars.d.ts
[R7]: https://nodejs.org/download/release/latest-lithium/docs/api/ffi.html
[R8]: https://github.com/libffi/libffi/blob/master/doc/libffi.texi
[R9]: https://docs.libuv.org/en/v1.x/misc.html
[R10]: https://docs.libuv.org/en/v1.x/stream.html
