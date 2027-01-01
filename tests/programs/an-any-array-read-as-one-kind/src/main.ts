// **An `any[]` that reaches a reader through `any` is read as what it holds.**
//
// `total(v: any)` reads `v as number[]`, and the array behind `v` was built as
// an `any[]`, whose slots are tagged values. The cast was believed, so C and
// LLVM read a tag as a number or followed one as a pointer, and the JVM threw a
// `ClassCastException` (#1961). Now an array whose every reader names one kind,
// and which only ever holds that kind, is built as that kind; and one that holds
// something else beside numbers or booleans is read slot by slot.
//
//   strings, numbers, booleans, objects   each filled, empty and grown
//   absences      `undefined` in a `(string | undefined)[]`, `null` in a
//                 `(Point | null)[]`, asked again through the `any[]`
//   askedAsAny    `typeof`, `===`, `join` and JSON through the `any[]` name
//   mixed         `[n, "s"]` read at its number
//   written       through a callback, `fill`, `splice`, a spread: what is stored
//                 through any name counts
//   thrown        a caught array
//   controls      the same readers over an array typed throughout
interface Point {
  x: number;
  name: string;
}

function letters(v: any): string {
  let text = "";
  for (const s of v as string[]) text += `${s}${s.length}`;
  return text;
}

function total(v: any): number {
  let sum = 0;
  for (const x of v as number[]) sum += x;
  return sum;
}

function trues(v: any): number {
  let count = 0;
  for (const b of v as boolean[]) if (b) count += 1;
  return count;
}

function points(v: any): string {
  let text = "";
  for (const p of v as Point[]) text += `${p.name}${p.x}`;
  return text;
}

export function strings(n: number): string {
  const filled: any[] = ["ab", "c"];
  const empty: any[] = [];
  const grown: any[] = [];
  for (let i = 0; i < n && i < 4; i++) grown.push(`g${i}`);
  return `${letters(filled)} ${letters(empty)} ${letters(grown)} ${filled.length}`;
}

export function numbers(n: number): string {
  const filled: any[] = [n, 2.5];
  const empty: any[] = [];
  const grown: any[] = [];
  for (let i = 0; i < n && i < 4; i++) grown.push(i);
  return `${total(filled)} ${total(empty)} ${total(grown)}`;
}

export function booleans(n: number): string {
  const filled: any[] = [n > 1, true, false];
  const empty: any[] = [];
  const grown: any[] = [];
  for (let i = 0; i < n && i < 4; i++) grown.push(i % 2 === 0);
  return `${trues(filled)} ${trues(empty)} ${trues(grown)}`;
}

export function objects(n: number): string {
  const filled: any[] = [{ x: n, name: "p" }, { x: 2, name: "q" }];
  const empty: any[] = [];
  const grown: any[] = [];
  for (let i = 0; i < n && i < 4; i++) grown.push({ x: i, name: "r" });
  return `${points(filled)} ${points(empty)} ${points(grown)}`;
}

function orDash(v: any): string {
  let text = "";
  const xs = v as (string | undefined)[];
  for (const s of xs) text += s === undefined ? "-" : s;
  xs.push(undefined);
  return text;
}

class Pin {
  at: number;
  constructor(at: number) {
    this.at = at;
  }
}

function pins(v: any): number {
  let sum = 0;
  const xs = v as (Pin | null)[];
  for (const p of xs) sum += p === null ? 100 : p.at;
  xs.push(null);
  return sum;
}

export function absences(n: number): string {
  const some: any[] = ["a", undefined, `b${n}`];
  const none: any[] = [new Pin(n), null];
  const read = `${orDash(some)} ${pins(none)}`;
  const asked = `${some[1] === undefined} ${some[3] === null} ${typeof some[3]} ${some.length}`;
  return `${read} ${asked} ${none[1] === null} ${none[2] === undefined} ${typeof none[2]} ${none[9] === undefined}`;
}

export function askedAsAny(n: number): string {
  const xs: any[] = [n, 2];
  const sum = total(xs);
  const kinds = `${typeof xs[0]} ${typeof xs[7]} ${xs[1] === 2} ${xs[1] === "2"}`;
  return `${sum} ${kinds} ${xs.join("+")} ${JSON.stringify(xs)} ${xs.indexOf(2)}`;
}

function first(v: unknown): number {
  return (v as number[])[0]! + 1;
}

function firstIs(v: unknown): string {
  return (v as boolean[])[0] ? "yes" : "no";
}

export function mixed(n: number): string {
  const xs: any[] = [n, "7"];
  const flags: any[] = [n > 1, "no"];
  return `${first(xs)} ${typeof xs[1]} ${firstIs(flags)} ${String(flags[1])}`;
}

function each(act: (xs: any[]) => void, xs: any[]): void {
  act(xs);
}

export function written(n: number): string {
  const called: any[] = [n, 1];
  each((xs) => {
    xs[0] = "s";
  }, called);
  const emptied: any[] = [n, 1];
  emptied.fill(undefined);
  const spliced: any[] = [n, 1];
  spliced.splice(1, 0, "s");
  const spread: any[] = [n, ...["s", undefined]];
  const longer: any[] = [n];
  longer.length = 3;
  // Reached as numbers only where every element is one, so none is here.
  if (String(n) === "never") return `${total(called)} ${total(emptied)} ${total(spliced)} ${total(spread)} ${total(longer)}`;
  return `${typeof called[0]} ${typeof emptied[0]} ${typeof spliced[1]} ${typeof spread[2]} ${typeof longer[2]}`;
}

export function thrown(n: number): string {
  try {
    const xs: any[] = ["ab", `c${n}`];
    throw xs;
  } catch (e) {
    let text = "";
    for (const s of e as string[]) text += s.length;
    return text;
  }
}

function controlLetters(v: any): string {
  let text = "";
  for (const s of v as string[]) text += `${s}${s.length}`;
  return text;
}

function controlTotal(v: any): number {
  let sum = 0;
  for (const x of v as number[]) sum += x;
  return sum;
}

export function controls(n: number): string {
  const strings: string[] = ["ab", "c"];
  const numbers: number[] = [n, 2.5];
  const none: string[] = [];
  return `${controlLetters(strings)} ${controlTotal(numbers)} ${controlLetters(none)}`;
}
