// expect: NTS1001 a computed property name is not supported by this lowering yet
//
// **A member keyed by `Symbol.iterator` is refused where it is read through an
// object type.** `hasIterator` views an `unknown` as a record whose one
// member is `[Symbol.iterator]` and tests whether that member is callable.
// The refusal cuts the three module-scope prints that call `hasIterator`.
// The program prints nothing, and node prints `false`, `true`, `true`.
//
// The checker identifies the unique symbol. Lowering reaches the member
// read, which requires a textual property name here.
//
// **Control** replaces the key with `"@@iterator"` in the view's type and in
// the read. The two objects supply the string key with a callable and a number,
// respectively. This agrees with node on C, LLVM and JVM, printing `true`,
// `true`, `true`.
//
// **Found by the React lane.** `getIteratorFn`
// (runtime/react/packages/shared/src/ReactSymbols.ts:35), React's test for an
// iterable child, is this shape: upstream reads
// `maybeIterable[MAYBE_ITERATOR_SYMBOL]` over `any`, and the typed port reads
// it through `{ [Symbol.iterator]?: unknown; ["@@iterator"]?: unknown }`. The
// child reconciler calls it from `createChild`, `updateSlot`, `updateFromMap`,
// `reconcileChildrenIteratable` and `reconcileChildFibersImpl`, so with the
// Array.isArray root
// (blockers/an-unknown-narrowed-by-isarray-passed-as-an-array) out of the
// way, it is what refuses `reconcileChildFibers` and cuts the module-scope
// initialisers of `reconcileChildFibers` and `mountChildFibers`; beginWork's
// `reconcileChildren` and `updatePortalComponent` stop there. Today the GTK
// counter's chain from `main` stops earlier, at the LazyComponent root.
function hasIterator(value: unknown): boolean {
  if (value === null || typeof value !== "object") {
    return false;
  }
  const record = value as { [Symbol.iterator]?: unknown };
  const method = record[Symbol.iterator];
  return typeof method === "function";
}

console.log(hasIterator({ "@@iterator": () => 1 }));
console.log(!hasIterator({ "@@iterator": 1 }));
console.log(!hasIterator("s"));
