// The control of `tests/programs/an-optional-method-a-literal-writes`: the same
// objects, called without asking whether the method is there.
interface Shown {
  show?(): string;
}

class N {
  n = 4;
  show(): string {
    return "n" + this.n;
  }
}

export function called(n: number): string {
  const all: Shown[] = [{ show() { return "own"; } }, new N()];
  let text = "" + (n | 0);
  for (const one of all) text += one.show!();
  return text;
}
