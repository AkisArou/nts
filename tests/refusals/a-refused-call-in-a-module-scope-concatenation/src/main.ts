// expect: NTS1003 this module-scope statement was dropped because it calls `describe`, which was refused above
//
// **A string built at module scope from a refused call costs one statement,
// not the module.** `describe` is refused (`new Proxy`), so the statement
// that concatenates its answer is cut and the rest of evaluation still runs:
// `after kept` is printed. A concatenation tests its result against the
// string limit and raises `RangeError` past it; that test reads the refused
// call's answer, and while excision took its branch for the statement's own
// control flow it dropped module evaluation whole -- "dropped whole rather
// than cut here", then `module#init` refused, so nothing ran.
//
// **Control:** `a-refused-call-in-a-module-scope-print`, the same refused call
// printed with no string built from it. It cuts the one statement with or
// without this fix.
function describe(): string {
  const p = new Proxy({ a: 1 }, {});
  return String(p.a);
}

const before = "kept";
console.log(before + " " + describe());
console.log("after " + before);
