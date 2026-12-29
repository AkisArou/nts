// **A subclass's `#label` is a second private name, never an override.** A
// private name is scoped to the class body that declares it, so `this.#label()`
// in `Base` reaches `Base`'s `#label` whatever class the instance is. nts
// dispatched private methods and accessors through a virtual slot, as if
// `Derived`'s spelling overrode `Base`'s, so `Base#describe` on a `Derived`
// answered `Derived`'s label: a silent wrong answer in typed code. Inside
// `Base`, `other.#label()` on a `Derived` is `Base`'s too. test262's
// `class/elements/private-{method,getter,setter}-brand-check-super-class`
// meet the same dispatch.
//
// The control, `tests/programs/a-private-method-a-subclass-names-apart`,
// differs in one thing: `Derived` spells its own private members `#own` and
// `#ownSize`, so nothing shares a spelling.
//
// Found by #1849's census of the test262 records.

class Base {
  #label(): string {
    return "base";
  }
  get #size(): number {
    return 1;
  }
  describe(): string {
    return `${this.#label()}:${this.#size}`;
  }
  peek(other: Derived): string {
    return other.#label();
  }
}

class Derived extends Base {
  #label(): string {
    return "derived";
  }
  get #size(): number {
    return 2;
  }
  own(): string {
    return `${this.#label()}:${this.#size}`;
  }
}

export function labels(n: number): string {
  const derived = new Derived();
  const parts: string[] = [];
  for (let i = 0; i < (n & 3); i++) {
    parts.push(derived.describe(), derived.own(), new Base().describe(), derived.peek(derived));
  }
  return parts.join(" ");
}
