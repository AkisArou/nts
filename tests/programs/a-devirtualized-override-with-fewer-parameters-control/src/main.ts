// The control for a-devirtualized-override-with-fewer-parameters: the override
// declares the base's parameter, so the copy that calls it directly passes
// exactly what it takes.

class Sub {
  last = 0;
  hook(mark: number): number {
    this.last = mark + 1;
    return mark;
  }
}

class Leaf extends Sub {
  hook(_mark: number): number {
    this.last = 5;
    return 7;
  }
}

function use(s: Sub, mark: number): number {
  return s.hook(mark) * 10 + s.last;
}

export function fewer(mark: number): number {
  return use(new Sub(), mark) * 100 + use(new Leaf(), mark);
}
