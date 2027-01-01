// The control of `tests/programs/literals-and-a-class-behind-one-interface`: one
// literal for each interface, which its table has always had room for.
interface Shown {
  show(): string;
}

class T {
  t: number;
  constructor(t: number) {
    this.t = t;
  }
  show(): string {
    return "t" + this.t;
  }
}

export function plain(n: number): string {
  const all: Shown[] = [
    {
      show() {
        return "first";
      },
    },
    new T(n),
  ];
  let text = "";
  for (const one of all) text += one.show();
  return text;
}

interface Twice {
  v: number;
  twice(): number;
}

export function receiver(n: number): number {
  const all: Twice[] = [
    {
      v: n,
      twice() {
        return this.v * 2;
      },
    },
  ];
  let total = 0;
  for (const one of all) {
    one.v += 1;
    total = total * 10 + one.twice();
  }
  return total;
}

interface Named {
  name(): string;
}

class Plain {
  name(): string {
    return "class";
  }
}

export function kept(n: number): string {
  const all: Named[] = [{ name() { return "inline"; } }, new Plain()];
  let text = "" + n;
  for (const one of all) text += one.name();
  return text;
}
