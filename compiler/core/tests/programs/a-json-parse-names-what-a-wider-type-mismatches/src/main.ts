// What a typed `JSON.parse` says of a text that is not its type, where the type
// is wider than a plain object, or the program lists the parsed object's keys.
// Node checks nothing and cannot be the oracle. Run by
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

function run(n: number): string {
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
