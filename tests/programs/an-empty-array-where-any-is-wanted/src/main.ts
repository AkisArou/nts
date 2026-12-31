// **`[]` where `any` or `unknown` is wanted is an empty array of anything.**
//
// The literal says nothing about what it holds, and neither did the slot's
// representation, so `f([])` for `f(v: any)` was refused as "an array literal
// that is not an array". At module scope the refusal took the statement with
// it, and with the statement every binding its calls write: a program that
// went on called through one of those, and died of a null pointer (#1955).
//
//   atModuleScope   what the module's own calls wrote, `[]` among them
//   kinds           how an empty array looks from an `any` and an `unknown`
//   nested          `[[]]`, `[[], n]`, as an argument
//   kept            in a property, an element, a result and a default
//   filled          numbers and strings stored through `unknown[]`
//   control         the same calls with an array that holds something
let trace = "";
const say = (text: string): string => {
  trace += `${text} `;
  return text;
};

function each(v: any): void {
  if (v === null) throw new TypeError("no");
  say(Array.isArray(v) ? `array ${v.length}` : typeof v);
}

function attempt(f: (v: any) => void, v: any): void {
  try {
    f(v);
  } catch (e) {
    say(e instanceof TypeError ? "caught" : "other");
  }
}

attempt(each, 1);
attempt(each, []);
attempt(each, null);
attempt(each, [[], []]);
const written = trace;

export function atModuleScope(n: number): string {
  return written + String(n);
}

function look(v: unknown): string {
  if (Array.isArray(v)) return `array of ${v.length}`;
  return typeof v;
}

function text(v: any): string {
  return JSON.stringify(v);
}

export function kinds(n: number): string {
  return `${look([])} ${look(n)} ${text([])} ${String(([] as any) instanceof Array)}`;
}

export function nested(n: number): string {
  return `${text([[]])} ${text([[], n])} ${text([[], [[]]])} ${look([[], []])}`;
}

function result(empty: boolean): any {
  if (empty) return [];
  return "text";
}

function defaulted(v: any = []): string {
  return text(v);
}

interface Held {
  given?: any;
  known: unknown;
}

export function kept(n: number): string {
  const held: Held = { given: [], known: [] };
  const list: any[] = [[], n];
  return `${text(held)} ${text(list)} ${text(result(true))} ${text(result(false))} ${defaulted()} ${defaulted([])}`;
}

export function filled(n: number): string {
  const slot: any = [];
  let later: any = [];
  if (n > 2) later = [];
  else later = n;
  if (text(later) === "[]") return "empty";
  const values = slot as unknown[];
  values.push(n);
  values.push("s");
  values[2] = null;
  return text(slot);
}

export function control(n: number): string {
  return `${look([n])} ${text([n, "s"])} ${text([[n]])} ${defaulted([n])}`;
}
