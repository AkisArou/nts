// expect: NTS1001 `n`, captured above its own declaration, where it has no value yet
//
// The shared default's read method has no capture storage (#1266). Only a
// call to that method would allocate the inner literal.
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
      const inner = { get value(): number { return n; } };
      return inner.value + this.marker;
    },
  }) {
    this.marker = x.marker;
  }
}

export function sharedDefaultData(n: number): number { return new SharedDefault(n).marker; }
export function suppliedDefaultData(): number { return new SharedDefault(0, new Plain()).marker; }
