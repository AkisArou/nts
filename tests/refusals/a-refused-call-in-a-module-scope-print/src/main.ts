// expect: NTS1003 this module-scope statement was dropped because it calls `describe`, which was refused above
//
// The control for `a-refused-call-in-a-module-scope-concatenation`: the same
// refused call, printed with no string built from it, so no string-limit test
// reads its answer. Only that one statement is cut, and `after kept` is
// printed.
function describe(): string {
  const p = new Proxy({ a: 1 }, {});
  return String(p.a);
}

const before = "kept";
console.log(describe());
console.log("after " + before);
