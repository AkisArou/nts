// **A tuple type is a claim about the array it was cast from.**
//
// `parts as [number]` calls an array of any length a tuple of one, and
// JavaScript spreads the array. The call read the type's positions alone, so
// `f(...(parts as [number]))` passed one argument of three and the parameters
// after it took their defaults: `1,0` where node says `1,2`.
//
//   called        a function, with and without defaults, and a method
//   constructed   `new`, and `super` with a `readonly [number]` parameter
//   shorter       an array with fewer elements than the type says
//   gathered      a rest parameter after the tuple's positions
//   optional      a string and a number parameter that may be left out
//   tails         `[a, ...rest]`, declared, assigned and as a parameter
//   nested        a claim inside an object, an array and a union
//   literals      an array literal and `Math.max` over a copy, right before
//   closures      a function held in a variable, right before
//   control*      a tuple built as one, and one read through a `const`
function pair(a = 0, b = 0): string {
  return a + "," + b;
}

function from(n: number): number[] {
  const parts: number[] = [];
  for (let i = 0; i < Math.abs(n) % 5; i++) parts.push(i + 1);
  return parts;
}

class Pair {
  a: number;
  b: number;
  constructor(a = 10, b = 20) {
    this.a = a;
    this.b = b;
  }
  with(a = 30, b = 40): string {
    return `${this.a},${this.b},${a},${b}`;
  }
  static text(a = 50, b = 60): string {
    return a + ";" + b;
  }
}

class Later extends Pair {
  constructor(parts: readonly [number]) {
    super(...parts);
  }
}

function capturing(a = 1, read = () => a, b = 2): string {
  return `${a}${read()}${b}`;
}

export function called(n: number): string {
  const parts = from(n);
  const p = new Pair();
  return `${pair(...(parts as [number]))} ${pair(9, ...(parts as [number]))} ${p.with(...(parts as [number]))} ${Pair.text(...(parts as [number]))}`;
}

export function constructed(n: number): string {
  const parts = from(n);
  const p = new Pair(...(parts as [number]));
  const q = new Later(parts as [number]);
  const r = new Later(parts as unknown as readonly [number]);
  return `${p.a} ${p.b} ${q.a} ${q.b} ${r.a} ${r.b}`;
}

export function shorter(n: number): string {
  const parts = from(n);
  return `${pair(...(parts as [number, number]))} ${pair(...(parts as [number, number, number] as unknown as [number, number]))} ${capturing(...([4] as number[] as [number]))}`;
}

function gather(a = 7, ...rest: number[]): string {
  rest.push(0);
  return `${a}:${rest.length}:${rest.join("-")}`;
}

export function gathered(n: number): string {
  const parts = from(n);
  const text = gather(...(parts as [number]));
  return `${text} ${gather(8, ...(parts as [number]))} ${parts.length}`;
}

function named(first = "none", second?: string): string {
  return first + "," + (second === undefined ? "absent" : second);
}

function counted(first = 0, second?: number): string {
  return first + "," + (second === undefined ? "absent" : second);
}

export function optional(n: number): string {
  const parts = from(n);
  const words = parts.map((part) => "w" + part);
  return `${named(...(words as [string]))} ${counted(...(parts as [number]))}`;
}

function tail([a, ...rest]: readonly [number]): string {
  return `${a}/${rest.length}/${(rest as number[]).join("-")}`;
}

export function tails(n: number): string {
  const parts = from(n);
  parts.push(9);
  const [a, ...rest] = parts as [number];
  let b = 0;
  let more: number[] = [];
  [b, ...more] = parts as [number];
  (rest as number[]).push(5);
  return `${a} ${rest.length} ${b} ${more.length} ${tail(parts as [number])} ${parts.length}`;
}

export function nested(n: number): string {
  const parts = from(n);
  const held = { parts } as unknown as { parts: [number] };
  const list = [parts, parts] as unknown as [number][];
  const maybe = (n > 0 ? parts : undefined) as [number] | undefined;
  return `${pair(...held.parts)} ${pair(...list[1]!)} ${maybe ? pair(...maybe) : "none"}`;
}

export function literals(n: number): string {
  const parts = from(n);
  const copy = [...(parts as [number])];
  const both = [0, ...(parts as [number]), 9];
  let most = -1;
  for (const part of copy) most = Math.max(most, part);
  return `${copy.length} ${both.join("-")} ${most}`;
}

const held = [
  (a = 0, b = 0): string => a + "," + b,
  (a = 7, b = 8, c = 9): string => `${a},${b},${c}`,
];

export function closures(n: number): string {
  let text = "";
  for (const each of held) text += each(...(from(n) as [number])) + " ";
  return text;
}

export function controlBuilt(n: number): string {
  const one: [number] = [n];
  const two: readonly [number, number] = [n, 2];
  return `${pair(...one)} ${pair(...two)} ${pair(...([n, 3] as [number, number]))} ${pair(...([n, 4] as const))}`;
}

export function controlArray(n: number): string {
  const parts = from(n);
  parts.push(9);
  const [a, ...rest] = parts;
  return `${a} ${rest.length} ${gather(5, ...parts)}`;
}
