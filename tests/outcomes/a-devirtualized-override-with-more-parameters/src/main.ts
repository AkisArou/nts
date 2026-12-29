// run: check

// The other direction of a-devirtualized-override-with-fewer-parameters: the
// copy of `use` for `Leaf` calls an override that declares one parameter more
// than the base, so the call fills that parameter's own default. The checker
// resolved the call at `Sub`, which has no such parameter, and the copy was
// invalid HIR (`CallArgumentCount`).
//
// Here and not in tests/programs because the JVM declines the override by name
// (NTS4009): its signature is not the one it overrides, so jvm-declines.known
// and jvm-verifies.known each hold a row for it. C and LLVM agree with node.

class Sub {
  last = 0;
  sized(mark: number): number {
    this.last = mark;
    return mark;
  }
}

class Leaf extends Sub {
  sized(mark: number, size = 9): number {
    this.last = size;
    return mark + size;
  }
}

function use(s: Sub, mark: number): number {
  return s.sized(mark) * 10 + s.last;
}

export function more(mark: number): string {
  return `${use(new Sub(), mark)} ${use(new Leaf(), mark)}`;
}
