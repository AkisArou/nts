// **A refused function in an object of functions stops by name where it is
// called.**
//
// `Object.setPrototypeOf` is a permanent boundary, so `detach` is refused. The
// object that holds it is kept, because its other functions work. Its slot used
// to hold null, and `api.detach("x")` was a SIGSEGV on C and LLVM that said
// nothing. Now the program says which function is missing, and why.
//
// The control is `api.plain`, which stands beside it in one object and runs, and
// the `typeof` of the refused one, which calls nothing.
function plain(tag: string): string {
  return "plain " + tag;
}
function detach(tag: string): string {
  return tag + String(Object.setPrototypeOf({}, null) === null);
}

const api = { plain, detach, nested: { arrow: (tag: string): string => detach(tag) } };

observe("plain", api.plain("a"));
observe("typeof", typeof api.detach + " " + typeof api.nested.arrow);
observe("refused", api.detach("x"));
done();
