// The class the interface holds inherits the refused method, and one below it
// overrides it. `U#show` runs; `T` has only `Base#show`, which stops by name.
//
// It read a null row and died of a segfault: a signature declared for `Base#show`
// from its override stood in for the body, and took the reason with it. Its
// control is the override itself.
interface Shown {
  show(): string;
}
class Base implements Shown {
  t = 1;
  show(l: Intl.LocalesArgument = undefined): string {
    return "t" + this.t;
  }
}
class T extends Base {
  u = 2;
}
class U extends Base {
  show(): string {
    return "u";
  }
}
const all: Shown[] = [new U(), new T()];
observe("control", all[0]!.show());
observe("inherited", all[1]!.show());
done();
