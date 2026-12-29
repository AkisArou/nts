// An object literal for a union whose members have the same names, and differ
// in what a `Map`, an array or a tuple of theirs holds. One member can hold what
// the literal writes: a `Map<string, Middle>` is no `Map<string, Leaf>`, and
// `[]` holds no element. The literal is built as that one.
//
// The control is a union whose members differ in a number and a string.

type Leaf = { end: boolean; next: Map<string, never> };
type Middle = { end: boolean; next: Map<string, Leaf> };
type Root = { end: boolean; next: Map<string, Middle> };
type View = Leaf | Middle | Root;

type Childless = { value: number; children: [] };
type Parent = { value: number; children: Childless[] };
type Tree = Childless | Parent;

type Counted = { kind: boolean; held: number };
type Named = { kind: boolean; held: string };

export function control(n: number): string {
  const counted: Counted | Named = { kind: true, held: n };
  const named: Counted | Named = { kind: false, held: `h${n}` };
  return `${counted.held + 1} ${named.held.length}`;
}

export function trie(n: number): string {
  const leaf: Leaf = { end: n > 0, next: new Map<string, never>() };
  const middle: Middle = { end: false, next: new Map([["b", leaf]]) };
  const root: View = { end: false, next: new Map([["a", middle]]) };
  const first = root.next.get("a");
  if (first === undefined) return "missing";
  return `${first.next.get("b")?.end} ${first.next.size} ${root.end}`;
}

export function children(n: number): string {
  const leaf: Childless = { value: n, children: [] };
  const left: Tree = { value: 1, children: [leaf] };
  const right: Tree = { value: 2, children: [leaf] };
  left.children[0].value = n + 1;
  return `${right.children[0].value} ${left.children[0] === right.children[0]} ${right.children.length}`;
}

for (const n of [0, 3]) {
  console.log(control(n));
  console.log(trie(n));
  console.log(children(n));
}
