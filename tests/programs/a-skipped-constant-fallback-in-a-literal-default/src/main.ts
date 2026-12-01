class C {
  marker: number;
  constructor(n: number, x = { marker: 4, get read(): number {
    const seven: number = 7; return seven ?? 2;
  } }) {
    this.marker = x.marker + x.read;
  }
}
export function run(n: number): number { return new C(n).marker; }
