class C {
  marker: number;
  constructor(n: number, x = {
    marker: 4,
    get value(): number {
      if (false) return n;
      return new C(0).marker + 3;
    },
  }) {
    this.marker = x.marker;
  }
}
export function run(n: number): number { return new C(n).marker; }
