// A module `var` read before its declaration runs holds `undefined`.
//
// A `var` is hoisted, and nothing assigns it until its declaration or another
// store runs. A function called before then reads `undefined`. The compiler
// folded a constant initializer into the slot's start, so the early read
// answered the initializer's value: `3` where node says `undefined`. Found by
// test262's types/boolean/S8.3_A1_T1.js and statements/function/S13_A19_T1.js.
//
// Where an access can come first, a number's slot keeps its type and one
// readiness flag says whether any store has run: a read whose context carries
// `undefined` answers it, `typeof` answers "undefined", and a store before the
// declaration counts as one, while the declaration still stores its own value
// at its statement.
//
// A reference whose type admits no `null` needs no flag: its slot starts as
// the null pointer, which is that `undefined`, and a reader typed `string |
// undefined` or `{ n: number } | undefined` reads it as one. A reference that
// may hold `null` has a flag, since its null pointer is then `null`.
//
// **The control** is a `var` no access reaches before its declaration, which
// keeps its constant start and needs no flag.

const seen: string[] = [];

function readLate(): number | undefined {
  return late;
}

function kindOfLate(): string {
  return typeof late;
}

function readText(): string | undefined {
  return text;
}

function readObject(): { n: number } | undefined {
  return object;
}

function kindOfObject(): string {
  return typeof object;
}

function readNullable(): string | null | undefined {
  return nullable;
}

function assignEarly(): void {
  early = 5;
}

function readEarly(): number | undefined {
  return early;
}

seen.push(String(readLate()), kindOfLate(), String(readText()));
seen.push(String(readObject() === undefined), kindOfObject(), String(readNullable()));
assignEarly();
seen.push(String(readEarly()));
var late = 3;
var text = "s";
var object = { n: 1 };
var nullable: string | null = null;
var early = 3;
seen.push(String(readLate()), kindOfLate(), String(readText()), String(readEarly()));
seen.push(String(readObject()?.n), kindOfObject(), String(readNullable()));

var settled = 7;

function readSettled(): number {
  return settled;
}

seen.push(String(readSettled()));

export function observed(n: number): string {
  return `${seen.join(",")}:${n}`;
}

export function afterEvaluation(n: number): number {
  return late + early + settled + (object.n + text.length) * n;
}
