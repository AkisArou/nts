class Distinct {
  n: number;
  constructor(n: number) { this.n = n; }
  valueOf(): number { return this.n; }
  toString(): string { return "printer"; }
}

function widened(n: number): Map<string, number> {
  const narrow = new Map<string, number>();
  const wide: Map<string, unknown> = narrow;
  wide.set("key", n ? new Distinct(n) : n);
  return narrow;
}

export function plus(n: number): string {
  for (const value of widened(n).values()) return "prefix:" + value;
  return "empty";
}

export function plusAssign(n: number): string {
  let text = "prefix:";
  for (const value of widened(n).values()) text += value;
  return text;
}

export function stringHintControl(n: number): string {
  for (const value of widened(n).values()) return String(value);
  return "empty";
}
