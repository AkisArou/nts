// One literal and a class behind an interface whose method is optional. The
// literal's `show?.()` answered `undefined` where node prints `own`, because the
// interface it is built as does not say the method is there.
//
// `tests/programs/an-optional-method-a-literal-writes` has the other questions,
// and its control calls the same objects with `show!()`.
interface Shown {
  show?(): string;
}

class N {
  show(): string {
    return "n";
  }
}

export function called(n: number): string {
  const all: Shown[] = [
    {
      show() {
        return "own";
      },
    },
    new N(),
  ];
  let text = "" + (n | 0);
  for (const one of all) text += one.show?.();
  return text;
}
