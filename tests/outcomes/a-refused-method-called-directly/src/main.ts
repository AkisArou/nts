// **A direct call of a refused method stops by name, after its arguments.**
//
// `T#show` is refused for its parameter, and `U#show` overrides it with none. The
// name `T#show` was declared from the override, so `t.show(said("en"))` passed an
// argument the declaration had no parameter for: invalid HIR, and nothing was
// emitted for the whole program. The call now evaluates the argument and runs the
// object's own method: `U`'s, which ignores it, or the row that ends the program
// with `T#show`'s refusal, where node prints `t1`.
//
// The control is the call on a `U`.
class T {
  t = 1;
  show(l: Intl.LocalesArgument = undefined): string {
    return "t" + this.t;
  }
}
class U extends T {
  show(): string {
    return "u";
  }
}
let log = "";
function said(text: string): string {
  log += text;
  return text;
}
const all: T[] = [new U(), new T()];
observe("control", all[0]!.show(said("en")));
observe("evaluated", log);
observe("refused", all[1]!.show(said("fr")));
done();
