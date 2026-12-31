// `V#show` compiles, and a call through `Shown` cannot pass its rest array: the
// interface's table has no row for it. Beside a literal the call ran the
// literal's `show` for a `V`, printing `own` where node prints `v0`. It stops by
// name. `S` overrides it with a method the row can hold, which is the control.
interface Shown {
  show(): string;
}
class V {
  show(...xs: number[]): string {
    return "v" + xs.length;
  }
}
class S extends V {
  show(): string {
    return "s";
  }
}
const all: Shown[] = [
  {
    show() {
      return "own";
    },
  },
  new S(),
  new V(),
];
observe("literal", all[0]!.show());
observe("control", all[1]!.show());
observe("rest", all[2]!.show());
done();
