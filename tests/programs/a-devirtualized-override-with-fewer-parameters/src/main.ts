// `use` is copied for the class each caller passes, and the copy for `Leaf`
// calls `Leaf#hook` directly. The checker resolved that call at `Sub`, so its
// arguments answered to `Sub#hook`: the copy passed one the override does not
// declare, and the program was invalid HIR (`CallArgumentCount`).
//
// JavaScript evaluates every argument and the override ignores the ones past
// its parameters, so `noted` counts each of them once, in order.

let calls = 0;
let order = 0;

function noted(n: number): number {
  calls++;
  order = order * 7 + n;
  return n;
}

class Sub {
  last = 0;
  hook(mark: number): number {
    this.last = mark + 1;
    return mark;
  }
  pair(a: number, b: number): number {
    this.last = a + b;
    return a - b;
  }
  usual(mark = 2): number {
    this.last = mark;
    return mark;
  }
  risky(mark: number): number {
    if (mark > 3) throw new Error("base");
    return mark;
  }
}

class Leaf extends Sub {
  hook(): number {
    this.last = 5;
    return 7;
  }
  pair(a: number): number {
    this.last = a;
    return a + 100;
  }
  usual(mark = 30): number {
    this.last = mark;
    return mark + 1;
  }
  risky(): number {
    if (this.last > 40) throw new Error("leaf");
    return 11;
  }
}

function use(s: Sub, mark: number): number {
  return s.hook(mark) * 10 + s.last;
}

export function fewer(mark: number): number {
  return use(new Sub(), mark) * 100 + use(new Leaf(), mark);
}

function usePair(s: Sub, mark: number): number {
  return s.pair(noted(mark), noted(mark + 1)) * 10 + s.last;
}

export function effects(mark: number): string {
  calls = 0;
  order = 0;
  const answers = `${usePair(new Sub(), mark)} ${usePair(new Leaf(), mark)}`;
  return `${answers} ${calls} ${order}`;
}

function useUsual(s: Sub): number {
  return s.usual() * 10 + s.last;
}

export function ownDefault(mark: number): string {
  return `${useUsual(new Sub())} ${useUsual(new Leaf())} ${mark}`;
}

function useRisky(s: Sub, mark: number): number {
  try {
    return s.risky(mark);
  } catch {
    return -1;
  }
}

export function caught(mark: number): string {
  return `${useRisky(new Sub(), mark)} ${useRisky(new Leaf(), mark)}`;
}

// The same through an interface, whose copy calls the class's own method.
interface Hook {
  put(mark: number, extra: number): number;
}
class Wide implements Hook {
  put(mark: number, extra: number): number {
    return mark * 10 + extra;
  }
}
class Box<T> implements Hook {
  held: T;
  puts = 0;
  constructor(held: T) {
    this.held = held;
  }
  put(mark: number): number {
    this.puts++;
    return mark + this.puts;
  }
}

function run(h: Hook, mark: number): number {
  return h.put(mark, 4) + 1;
}

export function throughAnInterface(mark: number): string {
  return `${run(new Wide(), mark)} ${run(new Box("a"), mark)}`;
}

// And through a union, whose call takes what its widest member declares.
class Left {
  move(by: number): number {
    return by * 3;
  }
}
class Right {
  moved = 0;
  move(): number {
    this.moved++;
    return this.moved;
  }
}

function move(either: Left | Right, by: number): number {
  return either.move(noted(by)) * 10;
}

export function throughAUnion(by: number): string {
  calls = 0;
  const answer = move(by > 1 ? new Left() : new Right(), by);
  return `${answer} ${calls}`;
}
