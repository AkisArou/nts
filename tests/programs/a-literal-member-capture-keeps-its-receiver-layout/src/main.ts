function capturingDefault(n: number, x = { get read(): number { return n; } }): number {
  n += 3;
  return x.read;
}

function constantDefault(n: number, x = { get read(): number { return 2; } }): number {
  n += 3;
  return x.read;
}

export function defaultCell(n: number): number { return capturingDefault(n); }
export function defaultControl(n: number): number { return constantDefault(n); }

interface Reader { compute(x: number): number }
interface Wide { base: number; compute(x: number | string): number }
function call(reader: Reader, n: number): number { return reader.compute(n); }

export function concreteSupply(n: number): number {
  const literal: Wide = {
    base: n + 5,
    compute(x: number | string): number {
      return n + this.base + (typeof x === "number" ? x : 0);
    },
  };
  return call(literal, n);
}

function inspect<T>(seed: number, stored: T): number {
  const box = { stored, get count(): number { return seed; } };
  return box.count;
}

export function genericSupply(n: number): number {
  return inspect(n, 2) + inspect(5, "word");
}

export function conditionalData(n: number): number {
  const a = { marker: 4, get value(): number { return 6; } };
  const b = { marker: 5, get value(): number { return 7; } };
  const x = n ? a : b;
  return x.marker;
}

export function loopData(n: number): number {
  let total = 0;
  for (let i = 0; i < (n & 7); ++i) {
    const b = { marker: 2, get value(): number { return 2; } };
    total += b.marker;
  }
  return total;
}

interface DefaultView { marker: number; read(): number }
class Plain implements DefaultView {
  marker = 5;
  read(): number { return 7; }
}

class SharedDefault {
  marker: number;
  constructor(n: number, x: DefaultView = {
    marker: 4,
    read(): number {
      // Only a call to read builds the inner literal.
      const inner = { get value(): number { return 2; } };
      return inner.value + this.marker;
    },
  }) {
    this.marker = x.marker;
  }
}

export function sharedDefaultData(n: number): number { return new SharedDefault(n).marker; }
export function suppliedDefaultData(): number { return new SharedDefault(0, new Plain()).marker; }
