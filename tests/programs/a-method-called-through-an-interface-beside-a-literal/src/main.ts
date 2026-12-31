// The control of `tests/outcomes/a-refused-method-called-through-an-interface`:
// the same calls where every method that arrives compiles.
//
//   plain       a class and a literal behind one interface
//   guarded     the call inside a `try`, where a method of the class can throw
//               and the literal's cannot; the literal's method was the only
//               declaration of the name, and the raising call had no signature
//   away        a class whose `show` is refused and one no call through the
//               interface can pass, both built and never held as the interface:
//               the literal is called directly, as without them
interface Shown {
  show(): string;
}

class T {
  t: number;
  constructor(t: number) {
    this.t = t;
  }
  show(): string {
    if (this.t % 3 === 2) throw new RangeError("t" + this.t);
    return "t" + this.t;
  }
}

function make(n: number): Shown {
  if (n % 2 === 0) {
    return {
      show() {
        return "own";
      },
    };
  }
  return new T(n);
}

export function plain(n: number): string {
  return make(0).show() + new T(3).show() + make(6 * Math.abs(n | 0) + 1).show();
}

function ask(one: Shown): string {
  try {
    return one.show();
  } catch (e) {
    return "caught " + (e as Error).message;
  }
}

export function guarded(n: number): string {
  return `${ask(make(0))} ${ask(make(3))} ${ask(make(5))} ${ask(make(Math.abs(n | 0)))}`;
}

interface Named {
  name(): string;
}

class Refused {
  r = 1;
  name(l: Intl.LocalesArgument = undefined): string {
    return "refused" + this.r;
  }
}

class Rest {
  name(...xs: number[]): string {
    return "rest" + xs.length;
  }
}

export function away(n: number): string {
  const own: Named = {
    name() {
      return "own" + n;
    },
  };
  const refused = new Refused();
  refused.r = n;
  return `${own.name()} ${refused.r} ${new Rest().name(1, n)}`;
}
