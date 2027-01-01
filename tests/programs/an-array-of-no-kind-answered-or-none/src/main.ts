// **An array of no kind, or none at all, under one name.**
//
// `x ? (x.items as string[]) : null` joins an array that takes the kind first
// written in it with a constant that is no array. Only the array is asked what
// it holds: on the JVM the constant was asked too, and the class did not verify
// (#1961).
//
//   orNull, orUndefined   the two ways a function answers that there is none
//   later                 a name that starts as `null` and is given the array
//   looked                whether there is one is asked of an array of another kind
//   controls              the constant returned apart; an array typed where made
class Bag {
  items: any = [];
}

class TypedBag {
  items: any = [] as string[];
}

function orNull(bag: Bag | null): string[] | null {
  return bag ? (bag.items as string[]) : null;
}

function orUndefined(bag?: Bag): string[] | undefined {
  return bag ? (bag.items as string[]) : undefined;
}

function apart(bag: Bag | null): string[] | null {
  if (!bag) return null;
  return bag.items as string[];
}

function typed(bag: TypedBag | null): string[] | null {
  return bag ? (bag.items as string[]) : null;
}

export function nullable(n: number): string {
  const names = orNull(new Bag());
  if (names) names.push("a", `n${n}`);
  return `${names!.join("+")} ${names!.length} ${orNull(null) === null}`;
}

export function optional(n: number): string {
  const names = orUndefined(new Bag());
  if (names) names.push("a", `n${n}`);
  return `${names!.join("+")} ${names!.length} ${orUndefined() === undefined}`;
}

export function apartControl(n: number): string {
  const names = apart(new Bag());
  if (names) names.push("a", `n${n}`);
  return `${names!.join("+")} ${names!.length} ${apart(null) === null}`;
}

export function typedControl(n: number): string {
  const names = typed(new TypedBag());
  if (names) names.push("a", `n${n}`);
  return `${names!.join("+")} ${names!.length} ${typed(null) === null}`;
}

function later(bag: Bag | null): string {
  let names: string[] | null = null;
  if (bag) names = bag.items as string[];
  return names ? names.join("+") : "none";
}

export function assigned(n: number): string {
  const bag = new Bag();
  (bag.items as string[]).push(`n${n}`);
  return `${later(null)} ${later(bag)}`;
}

class Slot {
  items: any = null;
}

function held(slot: Slot): number {
  const items = slot.items as unknown[] | null;
  if (!items) return -1;
  return items.length;
}

export function looked(n: number): string {
  const none = new Slot();
  const some = new Slot();
  some.items = [];
  (some.items as string[]).push("q", `n${n}`);
  return `${held(none)} ${held(some)} ${(some.items as string[]).join()}`;
}
