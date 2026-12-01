class C {
  v: number;
  constructor(a: number, x = { get value(): number { if (false) return a; return 7; } }) {
    this.v = x.value;
  }
}
export function run(n: number): number {
  const x = { get value(): number { /*bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb*/ return n + new C(0).v; } };
  return x.value;
}
