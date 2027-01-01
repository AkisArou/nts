type Tree = Tree[];
type Json = string | number | boolean | null | Json[] | { [key: string]: Json };

function depth(value: Tree): number {
  let levels = 0;
  while (value.length > 0) {
    value = value[0];
    levels++;
  }
  return levels;
}

export function array(): string {
  const built: Tree = [[[]]];
  built[0].push([]);
  const parsed: Tree = JSON.parse(JSON.stringify(built));
  return JSON.stringify(parsed) + "/" + depth(parsed);
}

function classifyChild(tree: Tree, index: number): string {
  const child = tree[index];
  return typeof child + "/" + Array.isArray(child);
}

export function absentElement(): string {
  return classifyChild([[]], 0) + "/" + classifyChild([[]], 1);
}

function guardedWidth(tree: Tree, index: number): number {
  const child = tree[index];
  if (Array.isArray(child)) return child.length;
  return -1;
}

export function arrayGuard(): string {
  const tree: Tree = [[[]]];
  return guardedWidth(tree, 0) + "/" + guardedWidth(tree, 1);
}

function firstWidth(tree: Tree | undefined): number {
  const first = tree?.[0];
  return first === undefined ? 0 : first.length;
}

export function optionalArray(): number {
  return firstWidth(undefined) + firstWidth([[[]]]);
}

function field(value: Json): number {
  if (value !== null && typeof value === "object" && !Array.isArray(value)) {
    const child = value["child"];
    if (Array.isArray(child)) {
      const item = child[1];
      if (typeof item === "number") return item;
    }
  }
  return 0;
}

export function document(seed: number): string {
  const built: Json = { child: [false, seed | 0], label: "child", absent: null };
  const parsed: Json = JSON.parse(JSON.stringify(built));
  return JSON.stringify(parsed) + "/" + field(parsed);
}

export function deep(): number {
  const levels = 100000;
  let value: Json = JSON.parse("[".repeat(levels) + "13" + "]".repeat(levels));
  let seen = 0;
  while (Array.isArray(value)) {
    value = value[0];
    seen++;
  }
  return seen + (typeof value === "number" ? value : 0);
}

type List = Entries[];
type Entries = { [name: string]: List };

function fromList(list: List): number {
  return fromEntries(list[0]);
}

function fromEntries(entries: Entries): number {
  return entries["next"].length;
}

export function mutual(): string {
  const entries: Entries = { next: [] };
  const list: List = [entries];
  const before = fromList(list);
  entries["next"] = [{ next: [] }];
  const parsed: List = JSON.parse(JSON.stringify(list));
  return before + "/" + fromEntries(entries) + "/" + fromList(parsed);
}

type Branches = { [name: string]: Branches };

export function dictionary(): string {
  const tree: Branches = { branch: { leaf: {} } };
  const branch = tree["branch"];
  branch["twig"] = {};
  const parsed: Branches = JSON.parse(JSON.stringify(tree));
  return Object.keys(parsed["branch"]).join(",") + "/" + JSON.stringify(parsed);
}

type Left = Right[];
type Right = Left[];

function takeRight(left: Left): Right {
  return left[0];
}

function rightDepth(right: Right): number {
  return right.length + right[0].length;
}

export function mutualArrays(): number {
  const left: Left = [[[]]];
  const right: Right = [[]];
  left.push(right);
  return rightDepth(takeRight(left)) + rightDepth(left[1]);
}

class Holder {
  tree: Tree = [[[]]];
  json: Json = { child: [false, 7] };
}

function update(box: Holder): string {
  box.tree[0].push([]);
  const value = box.json;
  if (value !== null && typeof value === "object" && !Array.isArray(value)) {
    const child = value["child"];
    if (Array.isArray(child)) child[0] = box.tree;
  }
  return JSON.stringify(box.json);
}

export function classField(): string {
  return update(new Holder());
}

type NestedNumber = number | readonly NestedNumber[];

function sumNested(values: readonly NestedNumber[]): number {
  let total = 0;
  for (let i = 0; i < values.length; i++) {
    const value = values[i];
    total += typeof value === "object" ? sumNested(value) : value;
  }
  return total;
}

export function widenedArray(): string {
  const leaf: number[] = [3, 4];
  const tree: NestedNumber[] = [leaf];
  tree[1] = leaf;
  tree.push(leaf);
  leaf[1] = 9;
  return sumNested(tree) + "/" + leaf[1] + "/" + (tree[0] === leaf);
}

export function widenedArrayControl(): string {
  const leaf: NestedNumber[] = [3, 4];
  const tree: NestedNumber[] = [leaf];
  tree[1] = leaf;
  tree.push(leaf);
  leaf[1] = 9;
  return sumNested(tree) + "/" + leaf[1] + "/" + (tree[0] === leaf);
}

interface Node { children: Node[] }
export function interfaceControl(): number {
  let value: Node = { children: [{ children: [{ children: [] }] }] };
  let depth = 0;
  while (value.children.length > 0) {
    value = value.children[0];
    depth++;
  }
  return depth;
}
