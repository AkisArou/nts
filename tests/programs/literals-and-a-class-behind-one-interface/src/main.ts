// **Several literals and a class behind one interface.**
//
// An interface's table has one row for a method, and two literals written for it
// are two methods; one that captures needs somewhere to keep what it captured.
// Literals alone keep each method in a field. A class has no such field, and a
// method reading `this` cannot be the closure a field holds, so there each
// literal is a type of its own, as a class would be, and the call chooses by the
// object. These were refused by name; the control has one literal for each
// interface.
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
    {
      show() {
        return "second";
      },
    },
    {
      show() {
        return "captured" + n;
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
    {
      v: 2,
      twice() {
        return this.v * 3;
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

/** One literal is kept in a variable first, at a type of its own. */
export function kept(n: number): string {
  const first = { name() { return "kept"; } };
  const all: Named[] = [first, { name() { return "inline" + n; } }, { name() { return "last"; } }, new Plain()];
  let text = first.name();
  for (const one of all) text += one.name();
  return text;
}

interface Held {
  v: number;
  held(): string;
}

class Late {
  before: string;
  v = 3;
  constructor(before: string) {
    this.before = before;
  }
  held(): string {
    return this.before + this.v;
  }
}

/** One literal, and a class that keeps the interface's `v` after a field of its own. */
export function elsewhere(n: number): string {
  const all = new Map<string, Held>();
  all.set("one", n > 0 ? new Late("late") : { v: n, held() { return "literal" + this.v; } });
  const one = all.get("one")!;
  one.v += 1;
  return one.held() + ":" + one.v;
}

function defaulted(first: string, one: Held = first === "" ? { v: 5, held() { return "none"; } } : new Late(first)): string {
  one.v *= 2;
  return one.held() + ":" + one.v;
}

/** The choice is a parameter's default. */
export function omitted(n: number): string {
  return defaulted("") + defaulted("d" + n) + defaulted("", new Late("given"));
}
