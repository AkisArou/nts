// **A call through an interface runs the object's own method or stops.**
//
// `T#show` is refused: its parameter's type has no representation. A class the
// interface's table could not hold used to leave the interface without one, so
// the call ran the only `show` declared under the interface's own name, the
// literal's: node prints `t1` and nts printed `own`. Now the class keeps its row
// and the row ends the program by name, with the refusal's reason, as a call
// through an interface the class declares does.
//
// What lifts it is a representation for the parameter, which turns this into
// agreement.
//
// The control is `tests/programs/a-method-called-through-an-interface-beside-a-
// literal`: the same call where every method compiles.
class T {
  t = 1;
  show(l: Intl.LocalesArgument = undefined): string {
    return "t" + this.t;
  }
}
interface Shown {
  show(): string;
}
const all: Shown[] = [
  {
    show() {
      return "own";
    },
  },
  new T(),
];
observe("literal", all[0]!.show());
observe("refused", all[1]!.show());
done();
