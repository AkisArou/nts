// The control for `tests/programs/a-private-method-a-subclass-respells`, which
// says why it exists: `Derived` names its private members apart from `Base`'s,
// so nothing shares a spelling.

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
  #own(): string {
    return "derived";
  }
  get #ownSize(): number {
    return 2;
  }
  own(): string {
    return `${this.#own()}:${this.#ownSize}`;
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
