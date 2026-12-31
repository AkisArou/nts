// **A guard asks the value, not the type it is narrowed to.**
//
// `any` is assignable to every type, so a parameter typed `K | string` can hold
// a number or `null`. It holds it with its tag, and a program checks it the way
// a library checks its arguments: `typeof v === "string"` first, then
// `v === null || typeof v !== "object"`. The second pair was answered from the
// type -- what is left of `K | string` is an object, so both were `false` -- and
// the read after them went through a pointer that was a number: a segfault.
//
//   guarded       the shape that crashed: `===` and `typeof` after a narrowing
//   absences      `null` and `undefined` told apart, by `===`, `!==` and `==`
//   nullable      a type that says `null` may be there and one that may not
//   described     `typeof` as a value, and in a `switch`
//   chosen        `Array.isArray`, `ArrayBuffer.isView` and `instanceof`
//   asserted      the same guards through `as` and `!`
//   held          the value in a module variable, a closure, a field, an array
//   chained       the guard's operand is an optional chain: `o?.signal != null`
//   control*      right before and after: `unknown`, a value of the declared
//                 type, a caught value, and a value from `JSON.parse`
//   lazily        a cache filled on first use keeps its answer
class K {
  h = 1;
}

function from(n: number): any {
  switch (n % 8) {
    case 0:
      return n * 1000 + 7;
    case 1:
      return 0;
    case 2:
      return n > 0;
    case 3:
      return null;
    case 4:
      return undefined;
    case 5:
      return "text";
    case 6:
      return ["p", "q"];
    default:
      return new K();
  }
}

function every(ask: (v: any) => string): string {
  let text = "";
  for (let i = 0; i < 8; i++) text += (i > 0 ? " " : "") + ask(from(i));
  return text;
}

function read(v: K | string): string {
  if (typeof v === "string") return "s";
  if (v === null || typeof v !== "object") return "no";
  return v instanceof K ? "k" + v.h : "other";
}

export function guarded(n: number): string {
  return `${every(read)} ${read(from(n))}`;
}

function which(v: K | string): string {
  if (typeof v === "string") return "s";
  const loose = v == null;
  if (v === undefined) return "u" + loose;
  if (null !== v) return "there" + loose;
  return "n" + loose;
}

export function absences(n: number): string {
  return `${every(which)} ${which(from(n))}`;
}

function maybe(v: K | string | null): string {
  if (typeof v === "string") return "s";
  if (v === null) return "n";
  if (typeof v !== "object") return "bad " + typeof v;
  return v instanceof K ? "k" + v.h : "other";
}

function given(v?: K | string): string {
  if (v === undefined) return "u";
  if (typeof v === "string") return "s";
  if (typeof v !== "object") return "no " + typeof v;
  if (v === null) return "null";
  return "o";
}

export function nullable(n: number): string {
  return `${every(maybe)} | ${every(given)} ${given()} ${maybe(from(n))}`;
}

function kind(v: K | string): string {
  if (typeof v === "string") return "s";
  return typeof v;
}

function switched(v: K | string): string {
  if (typeof v === "string") return "s";
  switch (typeof v) {
    case "object":
      return "o";
    default:
      return "other";
  }
}

export function described(n: number): string {
  return `${every(kind)} | ${every(switched)} ${kind(from(n))}`;
}

function listed(v: string[] | string): string {
  if (typeof v === "string") return "s";
  if (!Array.isArray(v)) return "no";
  return "a" + v.length;
}

function viewed(v: Uint8Array | string): string {
  if (typeof v === "string") return "s";
  if (!ArrayBuffer.isView(v)) return "no";
  return "v" + v.length;
}

function made(v: K | string[] | string): string {
  if (typeof v === "string") return "s";
  if (Array.isArray(v)) return "a" + v.length;
  if (!(v instanceof K)) return "neither";
  return "k" + v.h;
}

export function chosen(n: number): string {
  return `${every(listed)} | ${every(viewed)} ${viewed(new Uint8Array(3))} | ${every(made)} ${made(from(n))}`;
}

function asserted1(v: K | string): string {
  if (typeof v === "string") return "s";
  if ((v as unknown) === null) return "n";
  if (typeof (v as unknown) !== "object") return "no";
  return "o";
}

function asserted2(v: K | string | undefined): string {
  if (typeof v === "string") return "s";
  if (v! === null) return "n";
  if (typeof v! !== "object") return "no";
  return "o";
}

export function asserted(n: number): string {
  return `${every(asserted1)} | ${every(asserted2)} ${asserted1(from(n))}`;
}

let kept: K | string = "start";

function askKept(): string {
  if (typeof kept === "string") return "s";
  if (kept === null || typeof kept !== "object") return "no";
  return "o";
}

function captured(v: K | string): string {
  const ask = (): string => {
    if (typeof v === "string") return "s";
    if (v === null || typeof v !== "object") return "no";
    return "o";
  };
  const first = ask();
  v = new K();
  return first + ask();
}

class Box {
  v: K | string;
  constructor(v: K | string) {
    this.v = v;
  }
  ask(): string {
    if (typeof this.v === "string") return "s";
    if (this.v === null || typeof this.v !== "object") return "no";
    return "o";
  }
}

function walked(vs: (K | string)[]): string {
  let text = "";
  for (const v of vs) {
    if (typeof v === "string") text += "s";
    else if (v === null || typeof v !== "object") text += "-";
    else text += "o";
  }
  return text;
}

export function held(n: number): string {
  const module = every((v) => {
    kept = v;
    return askKept();
  });
  const closure = every((v) => captured(v));
  const field = every((v) => new Box(v).ask());
  return `${module} | ${closure} | ${field} | ${walked([from(n), from(0), from(3), from(5), from(7)])}`;
}

interface Options {
  signal?: K | string | null;
  inner?: { deep?: K | string; depth?: number };
  colors?: () => number;
}

function chain(o?: Options): string {
  let text = "";
  if (o?.signal != null) text += typeof o.signal === "string" ? "s" : "+";
  if (o?.signal === null) text += "n";
  if (o?.signal !== undefined) text += "d";
  if (o?.signal instanceof K) text += "k";
  if (o?.inner?.deep !== undefined) text += "i" + typeof o?.inner?.deep;
  if (typeof o?.inner?.depth === "number") text += "#" + o.inner.depth;
  if (typeof o?.colors === "function") text += "c" + o.colors();
  return text === "" ? "-" : text;
}

export function chained(n: number): string {
  const asks = every((v) => {
    const o: Options = {};
    o.signal = v;
    return chain(o);
  });
  const inner = every((v) => {
    const o: Options = { inner: {} };
    o.inner!.deep = v;
    return chain(o);
  });
  return `${asks} | ${inner} ${chain({ signal: from(n) })}`;
}

export function controlChained(n: number): string {
  const k = new K();
  const told: Options = { signal: k, inner: { deep: "x", depth: n }, colors: () => n + 1 };
  return `${chain()} ${chain({})} ${chain({ signal: null })} ${chain(told)}`;
}

function open(v: unknown): string {
  if (typeof v === "string") return "s";
  if (v === null || typeof v !== "object") return "no";
  return "o";
}

export function controlUnknown(n: number): string {
  return `${every(open)} ${open(from(n))}`;
}

export function controlDeclared(n: number): string {
  const k = new K();
  k.h = n;
  return `${read(k)} ${read("x")} ${maybe(null)} ${maybe(k)} ${which(k)} ${listed(["a"])} ${listed("a")}`;
}

export function controlCaught(n: number): string {
  try {
    throw from(n);
  } catch (e) {
    if (typeof e === "string") return "s";
    if (e === null || typeof e !== "object") return "no " + typeof e;
    return "o";
  }
}

export function controlParsed(n: number): string {
  const texts = ["12", "null", '{"h":4}', '"t"', "[1]", "true"];
  let text = "";
  for (const one of texts) text += open(JSON.parse(one)) + given(JSON.parse(one)) + " ";
  return text + open(JSON.parse(JSON.stringify(n)));
}

let cache: K | string | null = null;
let fills = 0;

function filled(): K | string {
  if (cache === null) {
    fills += 1;
    cache = new K();
  }
  return cache;
}

export function lazily(n: number): string {
  cache = null;
  fills = 0;
  const same = filled() === filled();
  cache = from(n) ?? "none";
  return `${same} ${fills} ${typeof cache}`;
}
