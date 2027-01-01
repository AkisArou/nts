// `JSON.parse` into a type that is no plain object: a dictionary, a string,
// number or boolean, a value that may be `null`, one of a set of literals, a
// union its value's own kind tells apart, and an `unknown` or `object` member.
//
// What a mismatch says is asserted where node is not the oracle, by the C and
// JVM execute tests over
// `compiler/core/tests/programs/a-json-parse-names-what-a-wider-type-mismatches`.

interface Point {
  x: number;
  y: number;
}

function whole(n: number): number {
  return Number.isFinite(n) ? n | 0 : 0;
}

export function dictionary(n: number): string {
  const table: Record<string, number> = JSON.parse('{"b":1,"a":' + whole(n) + ',"10":3,"b":4}');
  let out = Object.keys(table).join(",");
  for (const key in table) out += " " + key + "=" + table[key];
  const points: Record<string, Point[]> = JSON.parse('{"p":[{"y":2,"x":' + whole(n) + "}]}");
  const nested: Record<string, Record<string, string>> = JSON.parse('{"a":{"b":"c"}}');
  return out + " " + points["p"][0].x + points["p"][0].y + nested["a"]["b"];
}

export function scalar(n: number): string {
  const text: string = JSON.parse('"a\\u0062c"');
  const number: number = JSON.parse(String(whole(n)));
  const truth: boolean = JSON.parse(n > 0 ? "true" : "false");
  return text + " " + text.length + " " + (number + 1) + " " + (truth ? "yes" : "no");
}

export function nullable(n: number): string {
  const point: Point | null = JSON.parse(n > 0 ? '{"y":2,"x":1}' : "null");
  const count: number | null = JSON.parse(n > 0 ? "null" : "4");
  return (point === null ? "none" : String(point.x)) + " " + (count === null ? "none" : String(count));
}

interface Setting {
  mode: "on" | "off" | "a \"quoted\" one";
  level: 1 | 2 | -3.5;
  ok: true;
}
export function literal(n: number): string {
  const setting: Setting = JSON.parse(
    n > 0 ? '{"mode":"\\u006fff","level":2,"ok":true}' : '{"mode":"a \\"quoted\\" one","level":-3.5,"ok":true}',
  );
  const top = JSON.parse('"b"') as "a" | "b";
  const same = setting.mode === "off";
  return setting.mode + " " + same + " " + setting.level + " " + setting.ok + " " + top;
}

interface Cell {
  value: string | number | boolean | number[] | Point | null;
}
export function mixed(n: number): string {
  const cells: Cell[] = JSON.parse(
    '[{"value":"s"},{"value":' + whole(n) + '},{"value":[1,2,3]},{"value":{"y":5,"x":4}},{"value":null},{"value":true}]',
  );
  let out = "";
  for (const cell of cells) {
    const value = cell.value;
    if (value === null) out += "null";
    else if (typeof value === "string") out += "string " + value;
    else if (typeof value === "number") out += "number " + value;
    else if (typeof value === "boolean") out += "boolean " + (value ? 1 : 0);
    else if (Array.isArray(value)) out += "array " + value.length;
    else out += "point " + value.x + value.y;
    out += ";";
  }
  return out;
}

interface Envelope {
  id: number;
  payload: unknown;
  rest: unknown[];
}
export function open(n: number): string {
  const envelope: Envelope = JSON.parse(
    '{"payload":{"a":[1,{"b":2}]},"id":' + whole(n) + ',"rest":[1,"two",null,[3]]}',
  );
  let out = typeof envelope.payload + " " + envelope.id;
  for (const value of envelope.rest) {
    out += " " + (value === null ? "null" : Array.isArray(value) ? "array" : typeof value);
  }
  return out;
}

// One way of reading an element, into two kinds of array: an array that allows
// `undefined` holds each value's tag, and one that does not holds the value.
export function sharedElements(n: number): string {
  const plain: boolean[] = JSON.parse(n > 0 ? "[true]" : "[false]");
  const open: (boolean | undefined)[] = JSON.parse("[false,true]");
  const counts: number[] = JSON.parse("[" + whole(n) + "]");
  const some: (number | undefined)[] = JSON.parse("[" + whole(n) + ",2]");
  const names: (string | null)[] = JSON.parse('["a",null]');
  const more: (string | null | undefined)[] = JSON.parse('["b",null]');
  return (
    String(plain[0]) + String(open[0]) + String(open[1]) + " " + (counts[0] + 1) + " " + String(some[0]) +
    String(some[1]) + " " + names[0] + String(names[1]) + more[0] + String(more[1])
  );
}

class Held {
  size = 1;
}

interface Left {
  side: "left";
  at: number;
}

interface Right {
  side: "right";
  name: string;
}

function which(value: Held | string | number | null): string {
  if (value === null) return "null";
  if (typeof value === "string") return "string " + value;
  if (typeof value === "number") return "number " + value;
  return value instanceof Held ? "held" : "other";
}

function sideOf(value: Left | Right | string): string {
  return typeof value === "string" ? value : "a side";
}

function pairOr(value: [number, number] | Date | string): string {
  return typeof value === "string" ? value : "not text";
}

// A place that may hold what no text writes, a class or a tuple, still takes
// the scalars it also holds, and tells the rest apart by itself.
export function besideAClass(n: number): string {
  const text = JSON.stringify("t" + whole(n));
  return (
    which(JSON.parse(String(whole(n)))) + " " + which(JSON.parse("null")) + " " +
    which(JSON.parse(text)) + " " + which(JSON.parse('{"size":4}')) + " " +
    sideOf(JSON.parse(text)) + " " + sideOf(JSON.parse('{"side":"left","at":1}')) + " " +
    pairOr(JSON.parse(text)) + " " + pairOr(JSON.parse("[1,2]"))
  );
}

// Two literals that differ in a lone surrogate are two readers.
export function loneSurrogates(n: number): string {
  const high: "\ud800" = JSON.parse('"\\ud800"');
  const low: "\udc00" = JSON.parse('"\\udc00"');
  return whole(n) + " " + high.charCodeAt(0) + " " + low.charCodeAt(0);
}

function append(value: unknown, text: string): void {
  (value as string[]).push(text);
}

function joined(value: unknown): string {
  const texts = value as string[];
  return texts[0] + texts[1];
}

// A program's own `any[]`, filled as the `string[]` it is read as, is none a
// parse built, though the program builds one too.
export function ownArray(n: number): string {
  const open: Record<string, unknown> = JSON.parse('{"a":' + whole(n) + "}");
  const own: any[] = [];
  append(own, "p");
  append(own, "q");
  return joined(own) + typeof open.a;
}

interface Pair {
  left: number;
  right: number;
}

function carried(value: any): any {
  return value as Pair;
}

const counters: { [name: string]: (value: any) => number } = {};
counters["one"] = (pair: Pair) => 1;

// A cast nothing reads through is the value it was given, and a handler that
// ignores its argument is called with any.
export function castAndCarried(n: number): string {
  const open: { data: any } = JSON.parse('{"data":{"right":' + whole(n) + "}}");
  return typeof carried(open.data) + " " + counters["one"](open.data);
}
