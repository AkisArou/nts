// expect: NTS1001 `n`, a name from an enclosing scope
//
// The shared inner literal's read method needs a concrete supplier layout
// (#1266). Its refusal leaves the outer getter and Plain control available.
interface View { marker: number; read(): number }
class Plain implements View { marker = 5; read(): number { return 7; } }
class C {
  marker: number;
  constructor(n: number, x = {
    get value(): number {
      const inner: View = { marker: 4, read(): number { return n + this.marker; } };
      return inner.marker;
    },
  }) {
    this.marker = x.value;
  }
}
export function run(n: number): number { return new C(n).marker; }
export function control(): number { const plain: View = new Plain(); return plain.read(); }
