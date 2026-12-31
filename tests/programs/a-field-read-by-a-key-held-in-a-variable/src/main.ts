// `o[k]` where the object's fields are known and only the run knows the key:
// a record, an interface under `keyof`, a record keyed by an enum, and a
// generic `get(o, k)`. Each was refused as "indexing `Options`, which is not
// an array". The key is found in the list its type gives, and the field that
// name has is read as `o.name` reads it.
//
// `a-field-read-by-a-key-held-in-a-variable-control` writes the names out.
// Keys outside the list arrive through a cast: they read as `undefined`, which
// is not the same as a field that is absent or holds `undefined`.

interface Options {
  readableHighWaterMark?: number;
  writableHighWaterMark?: number;
}

export function readMark(readable: boolean, size: number): number {
  const options: Options = readable ? { readableHighWaterMark: size } : { writableHighWaterMark: size };
  const key: keyof Options = size > 2 ? "readableHighWaterMark" : "writableHighWaterMark";
  return options[key] ?? -1;
}

type Side = "left" | "right" | "top";
const sides: Side[] = ["left", "right", "top"];
const widths: Record<Side, number> = { left: 1, right: 2.5, top: -3 };

export function sum(times: number): number {
  let total = 0;
  for (let i = 0; i < 9 && i < times; i++) for (const side of sides) total += widths[side] * i;
  return total;
}

enum Level { Low = "low", High = "high" }
const labels: Record<Level, string> = { [Level.Low]: "calm", [Level.High]: "loud" };
enum Code { None, Some = 5, Below = -1 }
const codes: Record<Code, string> = { [Code.None]: "none", [Code.Some]: "some", [Code.Below]: "below" };

export function byEnum(high: boolean, some: boolean): string {
  const code = some ? Code.Some : high ? Code.Below : Code.None;
  return `${labels[high ? Level.High : Level.Low]} ${codes[code]} ${codes[-0 as Code]}`;
}

interface Row { name: string; size: number; ok: boolean; note?: string; next: Row | null; tags: string[] }
function get<T, K extends keyof T>(o: T, k: K): T[K] {
  return o[k];
}
const row: Row = { name: "first", size: 4, ok: true, next: null, tags: ["a", "b"] };
const other: Row = { name: "", size: 0, ok: false, note: "n", next: row, tags: [] };

export function generic(first: boolean): string {
  const o = first ? row : other;
  return `${get(o, "name").length} ${get(o, "size") + 1} ${get(o, "ok")} ${get(o, "note")} ${get(o, "next")?.name} ${get(o, "tags").length}`;
}

function text(o: Row, k: keyof Row): string {
  const v = o[k];
  if (typeof v === "string") return `string ${v}`;
  if (typeof v === "number") return `number ${v + 1}`;
  if (v === undefined) return "undefined";
  if (v === null) return "null";
  return typeof v === "boolean" ? `boolean ${!v}` : Array.isArray(v) ? `array ${v.length}` : `row ${v.name}`;
}
const names: (keyof Row)[] = ["name", "size", "ok", "note", "next", "tags"];

export function mixed(first: boolean, second: boolean): string {
  return names.map((name) => text(first === second ? row : other, name)).join();
}

// Two classes that keep the fields of one interface at different places.
interface Point { x: number; y: number }
class Plain implements Point { x = 1; y = 2; }
class Tagged implements Point { tag = "t"; y = 20; x = 10; }
function along(p: Point, k: keyof Point): number {
  return p[k];
}
console.log(along(new Plain(), "x") + along(new Plain(), "y") * 100);
console.log(along(new Tagged(), "x") + along(new Tagged(), "y") * 100);

// An absent field, a field that holds `undefined` and a name nothing has.
interface Gaps { a?: number; b: number | undefined; c: string | null; d?: string }
function gap(o: Gaps, k: keyof Gaps): string {
  return `${o[k] === undefined} ${o[k] === null} ${typeof o[k]} ${o[k] ?? "none"} ${o[k] ? 1 : 0}`;
}
const full: Gaps = { a: 0, b: undefined, c: null, d: "" };
const bare: Gaps = { b: 4, c: "x" };
const listed: string[] = ["a", "b", "c", "d", "e"];
for (const k of listed as (keyof Gaps)[]) {
  console.log(`${k}: ${gap(full, k)} | ${gap(bare, k)}`);
}
console.log(`${"a" in full} ${"a" in bare} ${"b" in full}`);
for (const k of ["left", "bottom"] as string[] as Side[]) {
  console.log(`${widths[k] === undefined} ${widths[k] ?? -9} ${typeof widths[k]} ${widths[k] ? 1 : 0}`);
  if (widths[k]) console.log("a width"); else console.log("no width");
}
const odd: number[] = [NaN, 0.5, 6, 4294967296, 5];
for (const code of odd as Code[]) console.log(codes[code] === undefined);

// Names no ASCII letter begins, and keys the program makes as it runs.
type Word = "" | "é" | "日本" | "a" | "ab" | "toString";
const words: Record<Word, number> = { "": 1, "é": 2, "日本": 3, a: 4, ab: 5, toString: 6 };
const a = "xa".slice(1);
for (const k of ["", a.slice(1), "é", "日" + "本", a, a + "b", "to" + "String"] as Word[]) console.log(`${k} ${words[k]}`);
for (const k of Object.keys(words) as Word[]) console.log(`${k} ${words[k]}`);

// Names of every length a comparison treats differently, asked for by keys cut
// from a text, and beside each a key that differs from it in one unit inside.
const sizes = {
  k: 1, no: 2, abc: 3, four: 4, sevenxx: 5, eightxxx: 6, "a-name-of-16-xyz": 7, "a-name-of-17-wxyz": 8,
};
type Sized = keyof typeof sizes;
const same = {
  "one name that is long 1 and ends in the same way": 1, "one name that is long 2 and ends in the same way": 2,
  "one name that is long 3 and ends in the same way": 3, "one name that is long 4 and ends in the same way": 4,
  "one name that is long 5 and ends in the same way": 5, "one name that is long 6 and ends in the same way": 6,
};
const cut = `${Object.keys(sizes).join("|")}|n|abd|abx|fxur|sevexxx|eightyxx|a-name-ov-16-xyz|a-name-of-18-wxyz`.split("|");
console.log(cut.map((k) => `${k} ${sizes[k as Sized] ?? -1}`).join());
for (const n of [6, 1, 7]) {
  const k = `one name that is long ${n} and ends in the same way` as keyof typeof same;
  console.log(`${same[k] ?? -1}`);
}

function maybe(o: Point | undefined, k: keyof Point): string {
  return `${o?.[k]} ${o?.[k] ?? "none"}`;
}
console.log(`${maybe(new Plain(), "x")} ${maybe(undefined, "x")}`);
