// Ten fields of several types, read and written by a key at several places.
// The places share the code that chooses the field, which a place of its own
// must not notice: the object, the key and the value written are each its own.

interface Entry {
  id: number;
  name: string;
  live: boolean;
  size: number;
  note?: string;
  owner: Entry | null;
  tags: string[];
  left: number;
  right: number;
  kind: "file" | "folder";
}

function entry(id: number, owner: Entry | null): Entry {
  return { id, name: `n${id}`, live: id % 2 === 0, size: id * 1.5, owner, tags: [`t${id}`], left: -id, right: id, kind: "file" };
}
const names: (keyof Entry)[] = ["id", "name", "live", "size", "note", "owner", "tags", "left", "right", "kind"];

function shown(value: Entry[keyof Entry]): string {
  if (value === undefined) return "undefined";
  if (value === null) return "null";
  if (typeof value === "object") return Array.isArray(value) ? `[${value.join()}]` : `<${value.name}>`;
  return `${typeof value} ${value}`;
}
function first(o: Entry, k: keyof Entry): string {
  return shown(o[k]);
}
function second(k: keyof Entry, before: string, o: Entry): string {
  return `${before}${shown(o[k])}`;
}
function put<K extends keyof Entry>(o: Entry, k: K, value: Entry[K]): void {
  o[k] = value;
}
function copy<K extends keyof Entry>(from: Entry, to: Entry, k: K): void {
  to[k] = from[k];
}

const root = entry(2, null);
const child = entry(3, root);
child.note = "noted";
for (const k of names) console.log(`${k}: ${first(root, k)} | ${second(k, "then ", child)}`);

put(root, "name", "renamed");
put(root, "size", 7);
put(root, "note", undefined);
put(root, "owner", child);
put(root, "tags", ["x", "y"]);
put(root, "kind", "folder");
for (const k of names) console.log(`${k}: ${first(root, k)}`);

const target = entry(9, null);
for (const k of names) if (k !== "id") copy(child, target, k);
console.log(names.map((k) => second(k, "", target)).join("; "));
console.log(`${target.tags === child.tags} ${target.owner === root} ${child.name} ${root.name}`);

for (const k of ["idx", "kin"] as string[] as (keyof Entry)[]) console.log(`${root[k] === undefined}`);
