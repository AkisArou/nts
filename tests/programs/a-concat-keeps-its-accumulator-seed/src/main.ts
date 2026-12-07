function numberText(value: number): string {
  return Number.isFinite(value) ? String(value) : "null";
}

export function plainSeed(n: number, part: string): string {
  const prefix = "[";
  let out = prefix + n + "x";
  for (let i = 0; i < (n & 3); i++) out += part;
  return out;
}

export function serializerSeed(n: number, a: string, b: string, c: string): string {
  let out = "[" + numberText(n) + "x";
  for (let i = 0; i < (n & 3); i++) out += a + b + c;
  return out;
}

export function finite(n: number): string {
  return "[" + n + "x";
}

export function mergedSeed(n: number, part: string): string {
  let out = (n & 1) !== 0 ? "[" + n + "x" : "Ω" + -n + "y";
  for (let i = 0; i < (n & 3); i++) out += part;
  return out;
}

function buildInLoop(n: number, part: string): string {
  let out = "x";
  for (let i = 0; i < (n & 3); i++) out += part;
  return out;
}

function buildOnce(n: number, part: string): string {
  return "x" + n + part;
}

export function builderCallee(n: number, part: string): string {
  return "[" + buildInLoop(n, part) + "]";
}

export function finiteCallee(n: number, part: string): string {
  return "[" + buildOnce(n, part) + "]";
}

function even(depth: number, n: number, part: string): string {
  if (depth === 0) return buildInLoop(n, part);
  return odd(depth - 1, n, part);
}

function odd(depth: number, n: number, part: string): string {
  if (depth === 0) return buildInLoop(n, part);
  return even(depth - 1, n, part);
}

export function recursiveCallee(n: number, part: string): string {
  return "[" + even(n & 3, n, part) + "]";
}
