// A factory runs the same class definition twice. Its two constructor values
// and their counters are independent. The alias control evaluates it once.
function factory(seed: number) {
  class Counter {
    static value = seed;
    static { Counter.value += 2; }
    static initial = Counter.value;
    static next(): number { return ++this.value; }
    static get stored(): number { return this.value; }
    static set stored(value: number) { this.value = value; }
  }
  return Counter;
}

export function twoEvaluations(seed: number): string {
  const first = factory(seed);
  const second = factory(seed + 10);
  first.stored += 1;
  return [first === second, first.initial, first.next(), second.next(),
          first.stored, second.stored].join(",");
}

export function oneEvaluation(seed: number): string {
  const first = factory(seed);
  const second = first;
  first.stored += 1;
  return [first === second, first.initial, first.next(), second.next(),
          first.stored, second.stored].join(",");
}

function expression(seed: number) {
  return class {
    static value = seed;
  };
}

export function classExpression(seed: number): string {
  const first = expression(seed);
  const second = expression(seed + 10);
  first.value += 1;
  return [first === second, first.value, second.value].join(",");
}

export function loop(seed: number): string {
  let previous: unknown;
  let result = "";
  for (let i = 0; i < 2; i++) {
    class Counter {
      static value = seed + i;
    }
    const same = previous === Counter;
    result += String(same) + ":" + String(Counter.value) + ";";
    previous = Counter;
  }
  return result;
}

export function methodValueControl(n: number): number {
  class Local {
    static twice(value: number): number { return value * 2; }
    static method(): (value: number) => number { return Local.twice; }
  }
  return Local.method()(n);
}

function captureClass() {
  class Local {}
  return () => Local;
}

export function capturedClassControl(): boolean {
  const read = captureClass();
  return read() === read();
}

export function inheritedStaticControl(n: number): number {
  class LocalBase { static value = 5; }
  class LocalDerived extends LocalBase {}
  return LocalDerived.value + n;
}

class Once {
  static value = 2;
  static next(): number { return ++Once.value; }
}
export function moduleControl(): boolean {
  const same = Once;
  const before = Once.next();
  return same === Once && same.next() === before + 1;
}
