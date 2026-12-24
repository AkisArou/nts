let trace = 0;

function record(step: number, value: number): number {
  trace = trace * 10 + step;
  return value;
}

function argumentsFor(value: number, mode: number): [number, number] {
  return [record(1, value), mode];
}

class Base {
  value: number;
  mode: number;
  constructor(value: number, mode: number) {
    this.value = record(2, value);
    this.mode = mode;
    if (mode === 1) throw new RangeError("base");
  }
}

function firstField(value: number, mode: number): number {
  const first = record(3, value * 2 + 1);
  if (mode === 2) throw new RangeError("first field");
  return first;
}

class First extends Base {
  constructor(value: number, mode: number) { super(value, mode); }
  first = firstField(this.value, this.mode);
}

class Second extends First {
  constructor(value: number, mode: number) { super(value, mode); }
  second = record(4, this.first + 5);
}

class Leaf extends Second {
  last = record(5, this.second * 2);
  constructor(value: number, mode: number) {
    super(...argumentsFor(value, mode));
    record(6, 0);
  }
}

export function construct(input: number): number {
  trace = 0;
  try {
    const made = new Leaf(input, input & 3);
    return trace * 1024 + made.last;
  } catch {
    return -trace;
  }
}

export function constructInOrder(input: number): number {
  trace = 0;
  const made = new Leaf(input, 0);
  return trace * 1024 + made.last;
}

// Give the forwarding control a direct guarded entry to the initializer too.
export function catchFirstField(input: number): number {
  trace = 0;
  try {
    return firstField(input, input & 3);
  } catch {
    return -trace;
  }
}
