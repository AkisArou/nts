class Distinct {
  n: number;
  constructor(n: number) { this.n = n; }
  valueOf(): number { return this.n; }
  toString(): string { return "printer"; }
}
export function plusAny(n: number): string {
  const x: any = n ? new Distinct(n) : n;
  return "prefix:" + x;
}
export function plusTyped(n: number): string {
  const x = new Distinct(n);
  return "prefix:" + x;
}
