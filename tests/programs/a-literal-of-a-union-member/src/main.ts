// An object literal whose place is a union (`hir/lower/literal_context.rs`):
// it is laid out as the member it is written for, so a read through that member
// finds each property where the member keeps it. The literal's own type may
// have fewer properties, or the same ones in narrower types.
//
// The control writes the same literals where one type is expected.

interface Timed {
  kind: "timed";
  handle: number | string;
  note?: string;
  done: boolean | null;
}

interface Named {
  kind: "named";
  name: string | null;
  parts: { [key: string]: number };
}

type Either = Timed | Named;

function read(either: Either): string {
  if (either.kind === "timed") {
    return `${typeof either.handle} ${either.handle} ${either.note} ${either.done}`;
  }
  let sum = 0;
  for (const key in either.parts) sum += either.parts[key];
  return `${either.name} ${sum}`;
}

export function control(n: number): string {
  const timed: Timed = { kind: "timed", handle: n, done: null };
  const named: Named = { kind: "named", name: null, parts: { a: n } };
  return `${read(timed)} ${read(named)}`;
}

export function declared(n: number): string {
  const timed: Either = { kind: "timed", handle: n, done: null };
  const named: Either = { kind: "named", name: null, parts: { a: n, b: 1 } };
  return `${read(timed)} ${read(named)}`;
}

function made(n: number): Either {
  if (n % 3 === 0) return { kind: "timed", handle: `h${n}`, done: true };
  return n % 3 === 1
    ? { kind: "timed", handle: n, note: "n", done: null }
    : { kind: "named", name: `n${n}`, parts: { b: n } };
}

export function returned(n: number): string {
  return `${read(made(n))} ${read(made(n + 1))} ${read(made(n + 2))}`;
}

export function placed(n: number): string {
  const every: Either[] = [
    { kind: "timed", handle: n, done: false },
    { kind: "named", name: null, parts: {} },
  ];
  const holder: { either: Either } = { either: { kind: "named", name: "h", parts: { c: n } } };
  let later: Either = every[0];
  later = { kind: "timed", handle: "late", done: null };
  return `${read(every[0])} ${read(every[1])} ${read(holder.either)} ${read(later)}`;
}

console.log(control(1));
console.log(declared(2));
console.log(returned(3));
console.log(placed(4));
