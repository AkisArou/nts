// Whether an object has a key that only the run knows, in every spelling. The
// answer comes from what made the object, never from the type it is held at.
//
// `a-key-asked-of-an-object-at-run-time-control` writes the keys out.

const spelled = (own: boolean, borrowed: boolean, listed: boolean, inside: boolean): string =>
  `${own ? 1 : 0}${borrowed ? 1 : 0}${listed ? 1 : 0}${inside ? 1 : 0}`;

const names = ["a", "b", "c", "d", "size", "grow", "toString", "0", "1", "2", "length", ""];

// A literal, with a getter and a method of its own.
export function literal(n: number): string {
  const o = { a: n, b: "b", get size() { return 1; }, grow() { return 2; } };
  return names
    .map((k) => spelled(Object.hasOwn(o, k), Object.prototype.hasOwnProperty.call(o, k), o.propertyIsEnumerable(k), k in o))
    .join();
}

// A class: its fields are its own, its methods and accessors are not.
class Base {
  a = 1;
  #hidden = 2;
  get size(): number {
    return this.#hidden;
  }
}
class Derived extends Base {
  b: number;
  c?: string;
  constructor(n: number) {
    super();
    this.b = n;
  }
  grow(): number {
    return this.a;
  }
}
export function ofAClass(n: number): string {
  const made: Base = n > 1 ? new Derived(n) : new Base();
  return names
    .concat("#hidden")
    .map((k) => spelled(Object.hasOwn(made, k), Object.prototype.hasOwnProperty.call(made, k), made.propertyIsEnumerable(k), k in made))
    .join();
}

// An optional field is a key where it was written, `undefined` included.
interface Loose {
  a?: number;
  b?: number;
  c?: number;
}
export function optional(n: number): string {
  const o: Loose = { b: n };
  if (n > 1) {
    o.a = undefined;
  }
  if (n > 2) {
    delete o.b;
  }
  return names
    .map((k) => spelled(o.hasOwnProperty(k), Object.prototype.hasOwnProperty.call(o, k), Object.prototype.propertyIsEnumerable.call(o, k), k in o))
    .join();
}

// An object seen through an interface that names less than it has.
interface Narrow {
  a: number;
}
class Wide {
  a = 2;
  b = 1;
  size(): number {
    return 3;
  }
}
export function narrower(n: number): string {
  const wide = { a: n, c: "c", d: true };
  const seen: Narrow[] = [wide, new Wide(), { a: n }];
  return seen
    .map((o) =>
      names.map((k) => spelled(Object.hasOwn(o, k), Object.prototype.hasOwnProperty.call(o, k), o.propertyIsEnumerable(k), k in o)).join() +
      `/${Object.hasOwn(o, "c")}${Object.hasOwn(o, "b")}${Object.hasOwn(o, "size")}${o.hasOwnProperty("a")}`)
    .join(" ");
}

// An array: its indices, and its `length`, which no loop lists.
export function array(n: number): string {
  const list = [n, 2];
  const holes: (number | undefined)[] = [, n, undefined];
  const byName = names.map((k) => spelled(Object.hasOwn(list, k), Object.prototype.hasOwnProperty.call(list, k), list.propertyIsEnumerable(k), k in list));
  const byNumber = [0, 1, 2, -1, 0.5, n].map((k) => spelled(Object.hasOwn(holes, k), Object.prototype.hasOwnProperty.call(holes, k), holes.propertyIsEnumerable(k), k in holes));
  return `${byName.join()} ${byNumber.join()}`;
}

export function string(s: string): string {
  return names
    .map((k) => `${Object.prototype.hasOwnProperty.call(s, k)}${s.hasOwnProperty(k)}${Object.prototype.propertyIsEnumerable.call(s, k)}`)
    .join();
}

export function record(k: string, n: number): string {
  const table: Record<string, number> = { a: n, b: 2 };
  table[k] = n;
  delete table["b"];
  return names
    .map((name) => `${Object.hasOwn(table, name)}${Object.prototype.hasOwnProperty.call(table, name)}${table.hasOwnProperty(name)}`)
    .join();
}

const tag = Symbol("tag");
const other = Symbol("other");
export function symbols(n: number): string {
  const marked = { a: n, [tag]: 1 };
  const keys: (string | symbol)[] = ["a", "b"];
  return `${keys.map((k) => String(Object.hasOwn({ a: n }, k))).join()}${Object.hasOwn(marked, tag)}${Object.hasOwn(marked, other)}${tag in marked}`;
}

// Each copy of a generic lays its literal out for itself, and the object is
// asked as it is laid out there.
function copied<T>(present: boolean, value: T, k: string): string {
  const source: { p?: T } = present ? { p: value } : {};
  const copy = { ...source };
  const own = { value, pq: 1 };
  return [Object.hasOwn(source, "p"), Object.hasOwn(source, k), Object.hasOwn(copy, "p"), Object.hasOwn(copy, k), k in source, Object.hasOwn(own, `${k}q`)]
    .map((has) => (has ? 1 : 0))
    .join("");
}
export function copies(n: number): string {
  const object: { id: number } | undefined = n > 1 ? { id: n } : undefined;
  const rows: string[] = [];
  for (const present of [true, false]) {
    for (const k of ["p", "", "none"]) {
      rows.push(copied(present, n, k), copied(present, "s", k), copied(present, n > 1, k), copied(present, object, k));
    }
  }
  return rows.join();
}

// A generic class that asks its own objects: each copy holds a state of its own
// types, so a question in one says nothing of how another is laid out.
const brand: unique symbol = Symbol("brand");
class Queue<T> {
  readonly held: T[] = [];
}
class Ends<I, O> {
  readonly into = new Queue<I>();
  readonly out = new Queue<O>();
}
class Pipe<I, O> {
  readonly [brand] = true;
  #ends = new Ends<I, O>();
  get into(): Queue<I> {
    if (!(brand in this) || this[brand] !== true) throw new TypeError("not a pipe");
    return this.#ends.into;
  }
  get out(): Queue<O> {
    if (!(brand in this)) throw new TypeError("not a pipe");
    return this.#ends.out;
  }
  asked(k: string): string {
    return `${k in this}${Object.hasOwn(this, k)}`;
  }
}
export function branded(n: number): string {
  const encode = new Pipe<string, { size: number }>();
  const decode = new Pipe<{ size: number }, string>();
  const same = new Pipe<number, number>();
  encode.into.held.push("a", "b");
  encode.out.held.push({ size: n });
  decode.into.held.push({ size: n + 1 });
  decode.out.held.push("c");
  same.out.held.push(n);
  const k = n > 1 ? "into" : "none";
  return [
    encode.into.held.join(""), encode.out.held[0].size, decode.into.held[0].size, decode.out.held[0], same.out.held[0],
    encode.asked(k), decode.asked(k), same.asked("#ends"),
  ].join();
}

// What is asked is no object: `in` and the borrowed method throw, into the
// handler of a caller too.
function borrowed(o: { a: number } | undefined, k: string): boolean {
  return Object.prototype.hasOwnProperty.call(o, k);
}
function within(v: unknown, k: string): boolean {
  return k in (v as object);
}
export function noObject(n: number): string {
  const seen: string[] = [];
  for (const ask of [() => borrowed(n > 1 ? { a: n } : undefined, "a"), () => within(n > 2 ? n : { a: 1 }, "a")]) {
    try {
      seen.push(String(ask()));
    } catch (e) {
      seen.push((e as Error).name);
    }
  }
  return seen.join();
}

// The object is evaluated before the key, and each once.
export function order(n: number): string {
  let steps = "";
  const o = (): { a: number } => { steps += "o"; return { a: n }; };
  const k = (): string => { steps += "k"; return n > 1 ? "a" : "b"; };
  const answers = [Object.hasOwn(o(), k()), Object.prototype.hasOwnProperty.call(o(), k()), k() in o()];
  return `${answers.join()} ${steps}`;
}
