// Typed JSON reports value-shape mismatches and keeps keys in source order
// when the program can list them. The type-boundary errors are asserted by
// `compiler/codegen/c/tests/execute.rs` and `compiler/codegen/jvm/tests/execute.rs`.
interface Setting {
  mode: "on" | "off";
  level?: 1 | 2;
  value?: string | number[] | null;
  table?: Record<string, number>;
  inner?: object;
}

interface Listed {
  a: number;
  b?: string;
  c: number | undefined;
}

interface Point {
  x: number;
  y: number;
}
interface Shape {
  corners: Point[];
}

function setting(text: string): string {
  const parsed: Setting = JSON.parse(text);
  return parsed.mode;
}
function listed(text: string): string {
  const parsed: Listed = JSON.parse(text);
  return Object.keys(parsed).join(",");
}
// Only the outer keys: nothing lists a `Point`'s.
function shallow(text: string): string {
  const parsed: Shape = JSON.parse(text);
  return Object.keys(parsed).join(",") + parsed.corners[0].x;
}

// What can list a parsed object's keys without naming its type: each has a type
// of its own, so nothing else lists it.
interface ByCast {
  t: number;
}
function castTo(value: ByCast): string {
  return Object.keys(value as unknown as Record<string, unknown>).join(",");
}
interface ByWider {
  w: number;
}
function written(value: { w: number; more?: string }): string {
  return JSON.stringify(value);
}
interface ByStore {
  s: number;
}
const holder: { value: any } = { value: 0 };
interface ByExport {
  e: number;
}
export function exported(text: string): ByExport {
  return JSON.parse(text);
}

function listedElsewhere(n: number): string {
  if (n === 17) return written(JSON.parse('{"w":1,"z":2}') as ByWider);
  if (n === 18) {
    holder.value = JSON.parse('{"s":1,"z":2}') as ByStore;
    return "stored";
  }
  if (n === 19) return String(exported('{"e":1,"z":2}').e);
  return castTo(JSON.parse('{"t":1,"z":2}') as ByCast);
}

enum Level { Low = 1, High = 2 }
interface EnumSetting { level: Level }
interface TupleSetting { pair: [number, string] }
type Figure = { kind: "circle"; radius: number } | { kind: "rectangle"; width: number };
interface TaggedSetting { figure: Figure }
interface Tree { value: number; children: Tree[] }

function newShapes(n: number): string {
  if (n === 21) {
    const value: EnumSetting = JSON.parse('{"level":3}');
    return String(value.level);
  }
  if (n === 22 || n === 23) {
    const value: TupleSetting = JSON.parse(n === 22 ? '{"pair":[2]}' : '{"pair":[2,false]}');
    return value.pair[1];
  }
  if (n < 28) {
    let source = '{"figure":{"kind":"circle","radius":2}}';
    if (n === 24) source = '{"figure":{"kind":"triangle","radius":2}}';
    if (n === 25) source = '{"figure":{"radius":2}}';
    if (n === 26) source = '{"figure":{"kind":"rectangle","width":false}}';
    const value: TaggedSetting = JSON.parse(source);
    return value.figure.kind;
  }
  const value: Tree = JSON.parse('{"value":1,"children":[{"value":false,"children":[]}]}');
  return String(value.children.length);
}

function viewOrString(text: string): string {
  const value: Uint8Array | string = JSON.parse(text);
  return typeof value === "string" ? value : String(value[0]);
}

function bigintOrString(text: string): string {
  const value: bigint | string = JSON.parse(text);
  return typeof value === "string" ? value : String(value + 1n);
}

function numberOrString(text: string): string {
  const value: number | string = JSON.parse(text);
  return typeof value === "string" ? value : String(value + 1);
}

function run(n: number): string {
  if (n === 29) return viewOrString('[1]');
  if (n === 30) return bigintOrString('1');
  if (n === 31) return viewOrString('"text"');
  if (n === 32) return bigintOrString('"text"');
  if (n === 33) return numberOrString('[1]');
  if (n === 34) return numberOrString('1');
  if (n === 35) return numberOrString('"text"');
  if (n > 20) return newShapes(n);
  if (n > 16) return listedElsewhere(n);
  if (n === 0) return setting('{"mode":"off","level":2,"value":[1],"table":{"a":1},"inner":[]}');
  if (n === 1) return setting('{"mode":"dim"}');
  if (n === 2) return setting('{"mode":"on","level":3}');
  if (n === 3) return setting('{"mode":"on","value":["a"]}');
  if (n === 4) return setting('{"mode":"on","value":true}');
  if (n === 5) return setting('{"mode":"on","table":{"a":1,"b c":"x"}}');
  if (n === 6) return setting('{"mode":"on","inner":1}');
  if (n === 7) {
    const parsed: number = JSON.parse('"7"');
    return String(parsed + 1);
  }
  if (n === 8) {
    const parsed: Point | null = JSON.parse('{"x":1}');
    return parsed === null ? "null" : String(parsed.x);
  }
  if (n === 9) {
    const parsed: Point[] = JSON.parse('[{"x":1,"y":2},{"x":1,"y":null}]');
    return String(parsed.length);
  }
  if (n === 10) return listed('{"a":1,"b":"s","c":2}');
  if (n === 11) return listed('{"a":1,"c":2,"d":3}');
  if (n === 12) return listed('{"a":1,"c":2,"b":"s"}');
  if (n === 13) return listed('{"a":1}');
  if (n === 14) return listed('{"a":1,"c":2,"__proto__":3}');
  if (n === 15) return shallow('{"corners":[{"z":0,"y":2,"x":1}]}');
  return shallow('{"corners":[{"x":1,"y":2}],"more":{}}');
}

export function report(n: number): number {
  try {
    console.log("parsed " + run(n));
  } catch (error) {
    if (error instanceof TypeError) console.log("TypeError: " + error.message);
    else console.log("other");
  }
  return n;
}
