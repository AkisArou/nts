// `JSON.parse` whose answer the program names no type for: a dictionary for
// an object, an array of unknown elements for an array, and the scalars as
// themselves, told apart by the ordinary narrowing.
//
// The control is the same data built by the program.

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function shown(value: unknown): string {
  if (Array.isArray(value)) {
    let text = "[";
    for (let at = 0; at < value.length; at++) text += shown(value[at]) + ";";
    return text + "]";
  }
  if (isRecord(value)) {
    let text = "{";
    for (const key of Object.keys(value)) text += key + "=" + shown(value[key]) + ";";
    return text + "}";
  }
  if (typeof value === "string") return "s" + value;
  if (typeof value === "number") return "n" + (Object.is(value, -0) ? "-0" : String(value));
  if (typeof value === "boolean") return "b" + value;
  return value === null ? "null" : "other";
}

export function everyKind(n: number): string {
  return shown(JSON.parse('{"a":' + (n | 0) + ',"b":[1.5,-0,"x\\u0041\\n",null,true,false],"c":{"d":{}},"e":[]}'));
}

export function scalars(n: number): string {
  return [String(n | 0), '"text"', "null", "true", " false ", "[]", "-0", "1e3"].map((text) => shown(JSON.parse(text))).join(" ");
}

export function keysInOrder(n: number): string {
  const value: unknown = JSON.parse('{"b":1,"10":2,"2":3,"a":' + (n | 0) + ',"b":4,"01":5}');
  return isRecord(value) ? Object.keys(value).join(",") + " " + shown(value["b"]) : "";
}

export function writtenBack(n: number): string {
  return JSON.stringify(JSON.parse('{ "z" : [ ' + (n | 0) + ' , { "y" : "\\t" } ] , "a" : null }'));
}

export function invalid(n: number): string {
  const texts = ["{", '{"a":' + (n | 0) + ",}", "[1 2]", "", "nul"];
  let said = "";
  for (const text of texts) {
    try {
      said += shown(JSON.parse(text));
    } catch (error: unknown) {
      said += error instanceof SyntaxError ? error.message + "|" : "other|";
    }
  }
  return said;
}

export function deep(n: number): number {
  const layers = 8192;
  const text = '{"next":['.repeat(layers) + String(n | 0) + "]}".repeat(layers);
  let value: unknown = JSON.parse(text);
  let depth = 0;
  while (isRecord(value)) {
    const next = value["next"];
    if (!Array.isArray(next)) return -1;
    value = next[0];
    depth++;
  }
  return depth * 1000 + Number(value);
}

export function control(n: number): string {
  const inner: Record<string, unknown> = {};
  inner["d"] = n;
  const items: unknown[] = [1.5, "x", null, true];
  const made: Record<string, unknown> = {};
  made["a"] = items;
  made["c"] = inner;
  return shown(made) + JSON.stringify(made);
}

// JSON.parse first applies the language's implicit string conversion.
export function converted(n: number): string {
  const number: any = n | 0;
  const absent: any = null;
  const text: any = String(n | 0);
  return shown(JSON.parse(number)) + shown(JSON.parse(absent)) + shown(JSON.parse(text));
}

class JsonText {
  constructor(private readonly number: number) {}
  toString(): string {
    return "[" + (this.number | 0) + "]";
  }
  valueOf(): string {
    return '"number hint"';
  }
}

export function objectIsConvertedToJsonText(n: number): string {
  const text: any = new JsonText(n);
  return shown(JSON.parse(text));
}

export function objectIsConvertedToJsonTextControl(n: number): string {
  return shown(JSON.parse(new JsonText(n).toString()));
}

export function symbolIsNotText(n: number): string {
  const value: any = Symbol(String(n));
  try {
    return shown(JSON.parse(value));
  } catch (error: unknown) {
    return error instanceof TypeError ? error.message : "other";
  }
}

export function anOwnProtoKey(n: number): string {
  const value: unknown = JSON.parse('{"b":0,"__proto__":' + (n | 0) + ',"a":1,"b":2}');
  return isRecord(value) ? Object.keys(value).join(",") + ":" + shown(value["__proto__"]) : "";
}

export function loneSurrogates(): string {
  const value: unknown = JSON.parse('["\\ud800","\\udfff"]');
  if (!Array.isArray(value)) return "not an array";
  const first: unknown = value[0];
  const last: unknown = value[1];
  if (typeof first !== "string" || typeof last !== "string") return "not strings";
  return first.charCodeAt(0) + "," + last.charCodeAt(0) + ":" + JSON.stringify(value);
}

function readElsewhere(text: string): unknown {
  return JSON.parse(text);
}

export function invalidFromAnotherCall(n: number): string {
  try {
    return shown(readElsewhere(n > 0 ? "[1 2]" : "[1,2]"));
  } catch (error: unknown) {
    return error instanceof SyntaxError ? error.message : "other";
  }
}
