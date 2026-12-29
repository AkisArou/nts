// `Object.keys`, `values`, `entries` and `for...in` over a type with optional
// properties (`hir/lower/own_keys.rs`): which of them an object has is a fact
// about the object, read from its presence bits, and `undefined` written there
// is a key like any other.
//
// The control has only required properties, whose list is the type's.

interface Point {
  x: number;
  y: number;
}

export function control(n: number): string {
  const point: Point = { x: n, y: n + 1 };
  let text = Object.keys(point).join();
  for (const value of Object.values(point)) text += String(value);
  return text;
}

interface Options {
  name: string;
  size?: number;
  hidden?: boolean;
}

function options(n: number): Options {
  if (n < 0) return { name: "bare" };
  if (n < 2) return { name: "sized", size: n };
  if (n < 4) return { name: "blank", size: undefined };
  return { name: "full", size: n, hidden: n > 5 };
}

export function keys(n: number): string {
  return Object.keys(options(n)).join();
}

export function entries(n: number): string {
  let text = "";
  for (const [key, value] of Object.entries(options(n))) text += key + "=" + String(value) + ";";
  return text;
}

export function values(n: number): string {
  let text = "";
  for (const value of Object.values(options(n))) text += typeof value + ",";
  return text;
}

export function walked(n: number): string {
  let text = "";
  const held = options(n);
  for (const key in held) text += key + ".";
  return text;
}

interface Slot {
  first: number;
  last?: string;
}

/** The last property may come and go: a key added goes last. */
export function lateAndLast(n: number): string {
  const slot: Slot = { first: n };
  const before = Object.keys(slot).join();
  slot.last = "l" + n;
  const added = Object.keys(slot).join();
  delete slot.last;
  const removed = Object.keys(slot).length;
  slot.last ??= "again";
  return `${before} ${added} ${removed} ${Object.keys(slot).join()}`;
}

interface Item {
  tag: string;
  value: number;
  extra?: string;
  padding?: number;
  reserve?: boolean;
}

/** No literal writes every property, and each writes its own in one order. */
export function merged(n: number): string {
  const items: Item[] = [
    { tag: "plain", value: n },
    { extra: "e", tag: "extra", value: n },
    { padding: 3, reserve: true, tag: "padded", value: n },
  ];
  return items.map((item) => Object.keys(item).join("+")).join();
}

class Profile {
  nickname?: string;
  age: number;
  constructor(age: number) {
    this.age = age;
  }
}

/** A class's optional field is defined, as `undefined`, by construction. */
export function aClass(n: number): string {
  const profile = new Profile(n);
  if (n > 3) profile.nickname = "nick";
  return Object.keys(profile).join();
}

interface Indexed {
  b?: number;
  2?: string;
  1?: string;
}

/** Array indices come first, ascending. */
export function indices(n: number): string {
  const held: Indexed = n > 2 ? { b: 1, 2: "two", 1: "one" } : { 2: "two" };
  return Object.keys(held).join();
}

function slot(n: number): Slot {
  if (n > 1) return { first: n, last: undefined };
  return { first: n };
}

export function written(n: number): string {
  const held = slot(n);
  return JSON.stringify(held) + Object.keys(held).length + ("last" in held) + Object.hasOwn(held, "last");
}
