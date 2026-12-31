// `o[k] = v` and the assignments that read first, where only the run knows the
// key. The object, the key and the value are evaluated once and in that order,
// whichever field is written.

type K = "a" | "b";
const log: string[] = [];
const t: Record<K, number> = { a: 1, b: 2 };
function object(): Record<K, number> { log.push("object"); return t; }
function key(k: K): K { log.push("key"); return k; }
function value(n: number): number { log.push("value"); return n; }
function say(what: string | number | undefined): void {
  console.log(`${what} [${log.join()}] ${t.a} ${t.b}`);
  log.length = 0;
}
object()[key("a")] = value(5); say("=");
object()[key("b")] += value(5); say("+=");
say(object()[key("b")]++);
say(++object()[key("a")]);
say(object()[key("a")]--);
say((object()[key("b")] **= value(2)));
say((object()[key("a")] ||= value(3)));
say((object()[key("a")] &&= value(0)));
say((object()[key("a")] ||= value(3)));

const some: Record<K, number | undefined> = { a: undefined, b: 7 };
function gaps(): Record<K, number | undefined> { log.push("object"); return some; }
say((gaps()[key("a")] ??= value(9)));
say((gaps()[key("b")] ??= value(10)));
const partial: { a?: number; b?: number } = {};
function fill(k: K, v: number): number { return (partial[k] ??= v); }
console.log(`${fill("a", 1)} ${fill("a", 2)} ${"b" in partial} ${fill("b", 3)} ${"b" in partial}`);

export function count(times: number, step: number): string {
  const totals: Record<K, number> = { a: 0, b: 0 };
  for (let i = 0; i < times && i < 20; i++) totals[i % 3 === 0 ? "a" : "b"] += step;
  return `${totals.a} ${totals.b}`;
}

// Fields of several types, through a generic.
interface Row { name: string; size: number; ok: boolean; note?: string; next: Row | null; tags: string[] }
function set<T, K extends keyof T>(o: T, k: K, v: T[K]): void { o[k] = v; }
function swap<T, K extends keyof T>(x: T, y: T, k: K): void { const kept = x[k]; x[k] = y[k]; y[k] = kept; }
const one: Row = { name: "one", size: 1, ok: true, next: null, tags: ["p"] };
const two: Row = { name: "two", size: 2, ok: false, note: "n", next: one, tags: ["q", "r"] };
function show(o: Row): string { return `${o.name} ${o.size} ${o.ok} ${o.note} ${o.next?.name} ${o.tags.join("+")}`; }
set(one, "name", "uno"); set(one, "size", 1.5); set(one, "ok", false); set(one, "note", "m"); set(one, "tags", ["s", "t"]);
console.log(show(one));
set(one, "note", undefined); set(one, "next", two); set(one, "next", null);
console.log(show(one));
for (const k of ["name", "size", "ok", "note", "tags"] as const) swap(one, two, k);
console.log(show(one)); console.log(show(two));

// Fields that hold references, written over while the old value is still used.
interface Tree { name: string; left: Tree | null; right: Tree | null; items: string[] }
type Side = "left" | "right";
function leaf(name: string): Tree { return { name, left: null, right: null, items: [] }; }
function insert(root: Tree, path: Side[], item: string): void {
  let at = root;
  for (const side of path) {
    let next = at[side];
    if (next === null) { next = leaf(at.name + side[0]); at[side] = next; }
    at = next;
  }
  at.items.push(item);
}
function depth(tree: Tree | null): number {
  let best = 0;
  if (tree) for (const side of ["left", "right"] as Side[]) best = Math.max(best, 1 + depth(tree[side]));
  return best;
}
const root = leaf("r");
insert(root, ["left", "right"], "a"); insert(root, ["left", "right"], "b"); insert(root, ["right"], "c");
function rotate(tree: Tree, from: Side, to: Side): void { const x = tree[from]; tree[from] = tree[to]; tree[to] = x; }
rotate(root, "left", "right");
console.log(`${depth(root)} ${root.left?.name} ${root.right?.name} ${root.right?.right?.items.join()}`);
const words: Record<K, string> = { a: "x", b: "y" };
for (let i = 0; i < 3; i++) { words[i % 2 ? "a" : "b"] += i; words.a = words.a + "."; }
console.log(`${words.a} ${words.b}`);
