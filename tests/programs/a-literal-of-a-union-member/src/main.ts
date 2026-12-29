// An object literal whose place is a union (`hir/lower/literal_context.rs`):
// it is laid out as the member it is written for, so a read through that member
// finds each property where the member keeps it. The literal's own type may
// have fewer properties, or the same ones in narrower types.
//
// The control writes the same literals where one type is expected.

interface Timed {
  kind: "timed";
  handle: number | string;
  note?: string;
  done: boolean | null;
}

interface Named {
  kind: "named";
  name: string | null;
  parts: { [key: string]: number };
}

type Either = Timed | Named;

function read(either: Either): string {
  if (either.kind === "timed") {
    return `${typeof either.handle} ${either.handle} ${either.note} ${either.done}`;
  }
  let sum = 0;
  for (const key in either.parts) sum += either.parts[key];
  return `${either.name} ${sum}`;
}

export function control(n: number): string {
  const timed: Timed = { kind: "timed", handle: n, done: null };
  const named: Named = { kind: "named", name: null, parts: { a: n } };
  return `${read(timed)} ${read(named)}`;
}

export function declared(n: number): string {
  const timed: Either = { kind: "timed", handle: n, done: null };
  const named: Either = { kind: "named", name: null, parts: { a: n, b: 1 } };
  return `${read(timed)} ${read(named)}`;
}

function made(n: number): Either {
  if (n % 3 === 0) return { kind: "timed", handle: `h${n}`, done: true };
  return n % 3 === 1
    ? { kind: "timed", handle: n, note: "n", done: null }
    : { kind: "named", name: `n${n}`, parts: { b: n } };
}

export function returned(n: number): string {
  return `${read(made(n))} ${read(made(n + 1))} ${read(made(n + 2))}`;
}

export function placed(n: number): string {
  const every: Either[] = [
    { kind: "timed", handle: n, done: false },
    { kind: "named", name: null, parts: {} },
  ];
  const holder: { either: Either } = { either: { kind: "named", name: "h", parts: { c: n } } };
  let later: Either = every[0];
  later = { kind: "timed", handle: "late", done: null };
  return `${read(every[0])} ${read(every[1])} ${read(holder.either)} ${read(later)}`;
}

type Expr = { kind: "lit"; value: number } | { kind: "block"; body: Step };
type Step = { kind: "emit"; expr: Expr } | { kind: "seq"; steps: Step[] };

function total(expr: Expr): number {
  return expr.kind === "lit" ? expr.value : totalOf(expr.body);
}

function totalOf(step: Step): number {
  if (step.kind === "emit") return total(step.expr);
  let sum = 0;
  for (const part of step.steps) sum += totalOf(part);
  return sum;
}

export function inside(n: number): number {
  return total({
    kind: "block",
    body: { kind: "seq", steps: [{ kind: "emit", expr: { kind: "lit", value: n } }, { kind: "seq", steps: [] }] },
  });
}

type Leaf = string | number;
type Branch = Leaf | Leaf[] | { [key: string]: Leaf };
type Tree = Leaf | Branch[] | { [key: string]: Branch };

function leaves(tree: Tree): number {
  if (typeof tree === "string" || typeof tree === "number") return 1;
  let sum = 0;
  if (Array.isArray(tree)) {
    for (const part of tree) sum += leaves(part);
  } else {
    for (const key in tree) sum += leaves(tree[key]);
  }
  return sum;
}

export function anArray(n: number): string {
  const tree: Tree = { a: [n, "s", n], b: "t", c: { d: n } };
  const list: Tree = [{ b: n }, ["x", n], n, []];
  return `${leaves(tree)} ${leaves(list)} ${JSON.stringify(tree)} ${JSON.stringify(list)}`;
}

type Outcome<T> = { done: true; value: T } | { done: false; why: string };

function outcome<T>(done: boolean, value: T): Outcome<T> {
  return done ? { done: true, value } : { done: false, why: "not yet" };
}

function counted(count: Outcome<number>): number | string {
  return count.done ? count.value + 1 : count.why;
}

function worded(word: Outcome<string>): number | string {
  return word.done ? word.value.length : word.why;
}

export function inACopy(n: number): string {
  return `${counted(outcome(n % 2 === 0, n))} ${worded(outcome(n % 3 === 0, `w${n}`))}`;
}

console.log(control(1));
console.log(declared(2));
console.log(returned(3));
console.log(placed(4));
console.log(inside(5));
console.log(inACopy(6));
console.log(inACopy(7));
console.log(anArray(8));
