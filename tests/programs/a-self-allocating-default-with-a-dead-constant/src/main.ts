class C {
  marker: number;
  constructor(n: number, x = {
    marker: 4,
    get value(): number {
      if (false) return 2;
      return new C(0).marker + 3;
    },
  }) {
    this.marker = x.marker;
  }
}
export function run(n: number): number { return new C(n).marker; }
