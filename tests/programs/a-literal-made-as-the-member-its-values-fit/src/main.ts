// An object literal written where a union is wanted is one of its members, and
// which one its values say: the members lay the same property out differently,
// so a literal made as another member is read wrong.
//
// `nameless` once made both of its literals as the first member, because the
// discriminant is no literal where it is written.
//
// The control writes the discriminant out.

type A = { kind: "a"; v?: number };
type B = { kind: "b"; v?: string };

const show = (u: A | B): string => (u.kind === "a" ? "a" + ((u.v ?? 0) + 1) : "b" + (u.v ?? "none").length);

export function control(n: number): string {
  return show({ kind: "a", v: n }) + show({ kind: "b", v: "s" + n });
}

function made(kind: "a" | "b", n: number, s: string): A | B {
  return kind === "a" ? { kind, v: n } : { kind, v: s };
}

export function nameless(n: number): string {
  return `${show(made("a", n, "xyz"))} ${show(made("b", n, "xyz"))}`;
}

export function shorthand(n: number): string {
  const kind = "a" as const;
  const v = n;
  return show({ kind, v });
}

type Signed = { s: 1; z?: number } | { s: -1; z?: string };

export function negative(n: number): string {
  const all: Signed[] = [{ s: 1, z: n }, { s: -1, z: "k" + n }, { s: -1 }];
  return all.map((t) => (t.s === 1 ? `${(t.z ?? 0) + 1}` : (t.z ?? "none"))).join();
}

type X = { k: string; x?: number };
type Y = { k: string; y?: string };

function parts(v: X | Y): string {
  let text = v.k;
  if ("x" in v) text += "x" + v.x;
  if ("y" in v) text += "y" + v.y;
  return text;
}

/** One that writes only what both members have can be read as either. */
export function either(n: number): string {
  const all: (X | Y)[] = [{ k: "p" }, { k: "q", x: n }, { k: "r", y: "t" + n }];
  return all.map((v) => `${parts(v)}:${(v as X).x === undefined}:${(v as Y).y === undefined}`).join();
}

export function nested(n: number): string {
  const held: { one: A | B; many: (A | B)[] } = { one: { kind: "b", v: "in" + n }, many: [{ kind: "a", v: n }] };
  return show(held.one) + show(held.many[0]!);
}
