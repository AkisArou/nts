interface Point { x: number }
const point: Point = { x: 1 };

function encoded(value: unknown): string | undefined { return JSON.stringify(value); }
function isDictionary(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function weight(value: unknown): number {
  let total = 1;
  if (Array.isArray(value)) {
    for (let i = 0; i < value.length; i++) total += weight(value[i]);
  } else if (isDictionary(value)) {
    for (const key of Object.keys(value)) total += key.length + weight(value[key]);
  }
  return total;
}

export function onlyParsed(text: string): number {
  return weight(JSON.parse(text)) + (encoded(point)?.length ?? 0);
}

export function withAnAuthoredInput(text: string): number {
  return onlyParsed(text) + weight(point);
}

type Scalar = string | number;
type Branch = Scalar | Scalar[] | { [key: string]: Scalar };
type Tree = Scalar | Branch[] | { [key: string]: Branch };

function weightBuiltins(value: Tree): number {
  let total = 1;
  if (typeof value === "number" || typeof value === "string") return total;
  if (Array.isArray(value)) {
    for (const part of value) total += weightBuiltins(part);
  } else {
    for (const key of Object.keys(value)) total += key.length + weightBuiltins(value[key]);
  }
  return total;
}

export function onlyBuiltins(n: number): number {
  const branch: Tree = { a: [n, "text"] };
  return weightBuiltins(branch) + (encoded(point)?.length ?? 0);
}
