// Concatenation planning reads program-wide facts (which parameters a callee
// takes over, loop accumulators, builders) and only a function with a
// concatenation asks for them. Here every function that concatenates calls
// functions that do not: a callee that returns a literal, one that hands its
// parameter back, one that stores it, and one that builds nothing. Their plans
// must not depend on whether the callees were asked.

let saved = "";

function label(n: number): string {
  return (n & 1) !== 0 ? "odd" : "even";
}

function handBack(text: string): string {
  return text;
}

function keep(text: string): string {
  saved = text;
  return text;
}

function width(text: string): number {
  return text.length;
}

export function describe(n: number): string {
  return "value " + label(n) + "/" + handBack(String(n)) + "/" + keep(label(n + 1));
}

export function describeThenRead(n: number): string {
  return describe(n) + "|" + saved + "|" + width(saved);
}

export function accumulate(n: number): string {
  let out = label(n);
  for (let i = 0; i < (n & 7); i++) {
    out = out + label(i) + ",";
  }
  return handBack(out);
}

export function appendKept(a: string, b: string): string {
  const head = keep(a);
  return head + b + handBack(b);
}

export function untouched(n: number): string {
  return label(n);
}
