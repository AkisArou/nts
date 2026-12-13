// expect-ir: c llvm: count call.extern(nts_set_new_f64) in literalFill >= 1
// expect-ir: c llvm: count call.extern(nts_set_new) in literalFill == 0
// expect-ir: c llvm: count call.extern(nts_set_add_f64) in literalFill >= 1
// expect-ir: c llvm: count call.extern(nts_set_has_f64) in literalFill >= 1
// expect-ir: c llvm: count call.extern(nts_set_key_at_f64) in literalFill >= 1
// expect-ir: c llvm: count call.extern(nts_map_key_at) in literalFill == 0
// expect-ir: jvm: count call.extern(nts_set_new_f64) in literalFill == 0
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in signedZeros >= 1
// expect-ir: c llvm: count call.extern(nts_set_delete_f64) in signedZeros >= 1
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in sameTypeAlias >= 1
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in growthDuringWalk >= 1
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in clearDuringWalk >= 1
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in forEachMutating >= 1
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in iterators >= 1
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in integerProbes >= 1
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in spreadNumbers >= 1
// expect-ir: c llvm: count call.extern(nts_map_keys_into) in spreadNumbers >= 1
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in spreadErased >= 1
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in fromSpreads >= 4
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in fromTaggedSpread == 0
// expect-ir: c llvm: count call.extern(nts_set_new) in fromTaggedSpread >= 2
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in widenedView == 0
// expect-ir: c llvm: count call.extern(nts_set_new) in widenedView >= 1
// expect-ir: c llvm: count call.extern(nts_set_add) in widenedView >= 1
// expect-ir: c llvm: count call.extern(nts_map_has) in widenedView >= 1
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in erasedView == 0
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in anyProbe == 0
// expect-ir: c llvm: count call.extern(nts_set_new) in anyProbe >= 1
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in unknownElements == 0
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in genericArgument == 0
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in sharedWriter == 0
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in made == 0
// expect-ir: c llvm: count call.extern(nts_set_new) in made >= 1
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in inField == 0
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in inArray == 0
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in inMapValue == 0
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in closureWriter == 0
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in capturedWriter == 0
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in closureNumbers >= 1
// expect-ir: c llvm: count call.extern(nts_set_add_f64) in Closure5#call >= 1
// expect-ir: c llvm: count call.extern(nts_set_key_at_f64) in closureNumbers >= 1
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in dispatchedWriters >= 1
// expect-ir: c llvm: count call.extern(nts_set_has_f64) in dispatchedWriters >= 1
// expect-ir: c llvm: count call.extern(nts_map_new_f64) in closureMapTotals >= 1
// expect-ir: c llvm: count call.extern(nts_map_value_at_f64) in closureMapTotals >= 1
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in generated__resume == 0
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in awaited__resume == 0
//
// A Set whose every writer adds a number keeps its elements in a raw f64
// column on C and LLVM; every other route keeps the tagged column for the
// whole allocation. Each tagged row below writes or probes something only a
// tagged column answers as node does, and reads its elements back through its
// own route, so a raw selection would change its answer. `anyProbe` is the
// exception: a tagged `Set<number>` probed through `any` compares the erased
// payload's bits as a double too, so its answer is the same either way, and
// only its prepared HIR shows the tagged selection.
//
// Route matrix: route -> raw row | tagged control.
//   literal init, add, has, for..of        -> literalFill | widenedView
//   SameValueZero: -0, +0, NaN             -> signedZeros, nanMembers
//   probe with a key of type any           -> (none) | anyProbe
//   probe with a non-number key            -> (none) | unknownElements
//   same-type alias                        -> sameTypeAlias | widenedView
//   view erased to unknown                 -> (none) | erasedView
//   Set<unknown> given only numbers        -> spreadErased | fromTaggedSpread
//   argument to a generic `<T>(s: Set<T>)` -> (none) | genericArgument
//   argument typed Set<number>, other
//     callers widening theirs              -> (none) | sharedWriter
//   returned from a function               -> (none) | returnedSet
//   stored in a field, array, Map value    -> (none) | inField, inArray, inMapValue
//   closure writer the proof sees, a
//     dispatched closure, a Map's closure  -> closureNumbers, dispatchedWriters,
//                                             closureMapTotals | closureWriter
//   writer captured from a parameter       -> (none) | capturedWriter
//   generator and async frames             -> (none) | generatorSet, asyncSet
//   growth, delete and re-add in a walk    -> growthDuringWalk, clearDuringWalk
//   forEach                                -> forEachMutating
//   keys, values, entries, destructuring   -> iterators
//   spread, Array.from                     -> spreadNumbers, spreadErased | fromTaggedSpread
//   new Set([...a]), new Set([...a, ...b])
//     from raw Sets                        -> fromSpreads | fromTaggedSpread
//
// Routes the lowering refuses today never reach the layout pass:
// `Set.prototype.add.call`/`.apply` (prototype reflection), `s.add.bind(s)`
// and a method read as a value (`const has = s.has`), `new Set(otherSet)`,
// an array literal spreading a `Set<unknown>` beside a `Set<number>`, a
// `forEach` callback that takes the Set as its third parameter, `union`,
// `intersection`, `difference`, `symmetricDifference`, `isSubsetOf` and
// `structuredClone`.

export function literalFill(seed: number): string {
  const s = new Set<number>([1, 2, seed, 2, NaN, NaN, -0, 0, 1.5]);
  for (let i = 0; i < 3 + (seed & 3); i++) s.add(i * 0.5);
  let text = "";
  for (const v of s) text += (Object.is(v, -0) ? "-0" : String(v)) + ",";
  return text + s.size + (s.has(-0) ? "z" : "") + (s.has(NaN) ? "n" : "") +
    (s.has(seed + 0.25) ? "y" : "") + (s.has(7) ? "s" : "");
}

export function signedZeros(seed: number): string {
  const s = new Set<number>();
  s.add(-0);
  s.add(0);
  const first = [...s][0];
  const removed = s.delete(seed < 0 ? 1 : 0);
  s.add(seed);
  s.add(-0);
  let text = "";
  for (const v of s) text += (Object.is(v, -0) ? "-0" : String(v)) + ";";
  return String(Object.is(first, -0)) + removed + s.has(-0) + text + s.size;
}

export function nanMembers(seed: number): string {
  const s = new Set<number>();
  s.add(NaN);
  s.add(0 / 0);
  s.add(seed - seed);
  s.add(Math.sqrt(-1 - seed * seed));
  const deleted = s.delete(NaN);
  s.add(NaN);
  return [...s].map((v) => String(v)).join() + s.size + deleted + s.has(NaN);
}

export function sameTypeAlias(seed: number): number {
  const s = new Set<number>();
  const alias: Set<number> = s;
  alias.add(seed);
  s.add(seed + 1);
  alias.add(seed);
  let answer = 0;
  for (const v of alias) answer = answer * 7 + v;
  return answer + s.size * 1000 + (alias.has(seed + 1) ? 1 : 0);
}

export function growthDuringWalk(seed: number): string {
  const s = new Set<number>([1, 2, 3]);
  const seen: number[] = [];
  let readded = false;
  for (const v of s) {
    seen.push(v);
    if (v === 1) {
      s.delete(2);
      for (let i = 10; i < 50 + (seed & 7); i++) s.add(i);
    } else if (v === 10 && !readded) {
      readded = true;
      s.delete(10);
      s.add(10);
      s.delete(11);
    }
  }
  return seen.length + ":" + seen.slice(0, 5).join() + ":" + seen[seen.length - 1] +
    ":" + s.size + s.has(2) + s.has(10) + s.has(11);
}

export function clearDuringWalk(seed: number): string {
  const s = new Set<number>([seed, seed + 1, seed + 2]);
  const seen: number[] = [];
  let cleared = false;
  for (const v of s) {
    seen.push(v);
    if (v === seed && !cleared) {
      cleared = true;
      s.clear();
      s.add(seed + 9);
      s.add(seed);
    }
  }
  return seen.join() + "|" + s.size;
}

export function forEachMutating(seed: number): number {
  const s = new Set<number>([0, 1]);
  let sum = 0;
  s.forEach((value, key) => {
    sum = (sum * 7 + key + value + seed) | 0;
    if (value === 0) {
      for (let i = 2; i < 30; i++) s.add(i);
      s.delete(1);
    }
  });
  return sum + s.size;
}

export function iterators(seed: number): number {
  const s = new Set<number>([seed, seed * 2, 3]);
  let answer = 0;
  for (const k of s.keys()) answer = answer * 5 + k;
  for (const v of s.values()) answer = answer * 3 + v;
  for (const [a, b] of s.entries()) answer = answer * 2 + a - b;
  for (const [a, b] of s.entries()) answer += a === b ? 1 : 100;
  return answer;
}

export function integerProbes(seed: number): number {
  const s = new Set<number>();
  for (let i = 0; i < 20; i += 2) s.add(i);
  let hits = 0;
  for (let i = 0; i < 20; i++) if (s.has(i)) hits++;
  for (let i = 0; i < 6 + (seed & 3); i++) s.delete(i);
  return hits * 100 + s.size;
}

export function spreadNumbers(seed: number): string {
  const s = new Set<number>([seed, -0, NaN, seed]);
  const spread = [...s];
  const from = Array.from(s);
  const values = [...s.values()];
  return spread.length + "," + from.length + "," + values.length + "," +
    Object.is(spread[1], -0) + Number.isNaN(from[from.length - 1]) + (values[0] === seed);
}

export function spreadErased(seed: number): string {
  const s = new Set<unknown>();
  s.add(seed);
  s.add(seed + 0.5);
  const out = Array.from(s);
  const spread = [...s];
  return typeof out[out.length - 1] + String(out[0]) + String(spread[spread.length - 1]) +
    typeof spread[0] + out.length;
}

export function fromSpreads(seed: number): number {
  const a = new Set<number>([seed, 1, 2]);
  const b = new Set<number>([2, 3, seed]);
  const both = new Set<number>([...a]);
  for (const v of b) both.add(v);
  const two = new Set<number>([...a, ...b]);
  let answer = 0;
  for (const v of both) answer = answer * 11 + v;
  for (const v of two) answer = answer * 3 + v;
  return answer + both.size * 100 + two.size + (two.has(3) ? 0.5 : 0);
}

// --- routes that keep the tagged column ---------------------------------

export function fromTaggedSpread(seed: number): string {
  const tagged = new Set<unknown>([seed, "1"]);
  const elements = [...tagged];
  elements.push(1);
  const both = new Set<unknown>(elements);
  let text = "";
  for (const v of both) text += typeof v + ",";
  return text + both.size + both.has(1) + both.has("1");
}

export function widenedView(seed: number): string {
  const s = new Set<number>();
  s.add(seed);
  const wide: Set<unknown> = s;
  wide.add("1");
  wide.add(1);
  let text = "";
  for (const v of wide) text += typeof v + ",";
  return text + s.has(1) + wide.has("1") + s.size;
}

export function erasedView(seed: number): string {
  const s = new Set<number>([seed]);
  const erased: unknown = s;
  let text = "";
  if (erased instanceof Set) {
    erased.add("x");
    for (const v of erased) text += typeof v;
  }
  return text + s.size;
}

export function anyProbe(seed: number): string {
  const s = new Set<number>([1, 2]);
  const key: any = seed < 0 ? 1 : "1";
  const gone: any = seed < 0 ? 2 : "2";
  return String(s.has(key)) + s.delete(gone) + s.size;
}

export function unknownElements(seed: number): string {
  const s = new Set<unknown>();
  s.add(seed);
  s.add(seed + 1);
  s.add(0);
  return String(s.has(String(seed))) + s.has(null) + s.has(false) + s.has(seed) + s.size;
}

function addAll<T>(s: Set<T>, value: T): void {
  s.add(value);
}

function describeAll<T>(s: Set<T>): string {
  let text = "";
  for (const v of s) text += typeof v;
  return text;
}

export function genericArgument(seed: number): string {
  const s = new Set<number>([seed]);
  addAll(s, seed + 1);
  const t = new Set<string>(["a"]);
  addAll(t, String(seed));
  addAll<unknown>(s, "2");
  return describeAll<unknown>(s) + s.size + t.size;
}

function fill(s: Set<number>, from: number): void {
  for (let offset = 0; offset < 3; offset++) s.add(from + offset);
}

export function sharedWriter(seed: number): string {
  const s = new Set<number>();
  fill(s, seed);
  const other = new Set<number>();
  fill(other, seed + 10);
  const wide: Set<unknown> = other;
  wide.add("x");
  fill(other, seed);
  let text = "";
  for (const v of wide) text += typeof v === "number" ? "n" : "s";
  return text + s.size + other.size;
}

function made(seed: number): Set<number> {
  const s = new Set<number>();
  s.add(seed);
  return s;
}

export function returnedSet(seed: number): string {
  const s: Set<unknown> = made(seed);
  s.add("x");
  let text = "";
  for (const v of s) text += typeof v;
  return text + s.size;
}

interface Holder {
  members: Set<unknown>;
}

export function inField(seed: number): string {
  const s = new Set<number>([seed]);
  const holder: Holder = { members: s };
  holder.members.add("x");
  let text = "";
  for (const v of holder.members) text += typeof v;
  return text + s.has(seed);
}

export function inArray(seed: number): string {
  const s = new Set<number>([seed]);
  const list: Set<unknown>[] = [s];
  list[0].add("y");
  let text = "";
  for (const v of list[0]) text += typeof v;
  return text + s.size;
}

export function inMapValue(seed: number): string {
  const s = new Set<number>([seed]);
  const outer = new Map<string, Set<unknown>>();
  outer.set("inner", s);
  outer.get("inner")?.add("z");
  let text = "";
  const inner = outer.get("inner");
  if (inner) for (const v of inner) text += typeof v;
  return text + s.size;
}

export function closureWriter(seed: number): string {
  const s = new Set<number>();
  const wide: Set<unknown> = s;
  const add = (value: unknown) => {
    wide.add(value);
  };
  add(seed);
  add("w");
  let text = "";
  for (const v of wide) text += typeof v;
  return text + s.size;
}

function writer(s: Set<unknown>): (value: unknown) => void {
  return value => {
    s.add(value);
  };
}

function reader(s: Set<unknown>): () => string {
  return () => {
    let text = "";
    for (const v of s) text += typeof v;
    return text;
  };
}

export function capturedWriter(seed: number): string {
  const s = new Set<number>([seed]);
  const update = writer(s);
  update("v");
  update(seed + 1);
  return reader(s)() + s.size;
}

export function closureNumbers(seed: number): string {
  const s = new Set<number>();
  const add = (value: number) => {
    s.add(value);
  };
  const has = (value: number) => s.has(value);
  add(seed);
  add(-0);
  add(0);
  add(NaN);
  add(seed);
  add(seed / 2);
  let text = "";
  for (const v of s) text += String(v) + ",";
  return text + s.size + has(0) + has(NaN) + has(seed + 0.5);
}

export function dispatchedWriters(seed: number): string {
  const s = new Set<number>();
  const writers: Array<(value: number) => void> = [
    value => {
      s.add(value);
    },
    value => {
      s.add(-value);
    },
  ];
  for (const write of writers) write(seed);
  let text = "";
  for (const v of s) text += String(v) + ",";
  return text + s.size + s.has(-seed);
}

export function closureMapTotals(seed: number): string {
  const totals = new Map<string, number>();
  const put = (key: string, amount: number) => {
    totals.set(key, (totals.get(key) ?? 0) + amount);
  };
  put("a", seed);
  put("b", -0);
  put("a", 3);
  put("c", NaN);
  let text = "";
  for (const [key, total] of totals) text += key + "=" + String(total) + ";";
  return text + totals.size;
}

function* generated(seed: number): Generator<string> {
  const s = new Set<number>([seed]);
  const wide: Set<unknown> = s;
  yield String(s.size);
  wide.add("g");
  let text = "";
  for (const v of wide) text += typeof v;
  yield text;
}

export function generatorSet(seed: number): string {
  let answer = "";
  for (const value of generated(seed)) answer += value + ";";
  return answer;
}

async function awaited(seed: number): Promise<string> {
  const s = new Set<number>([seed]);
  await Promise.resolve(0);
  const wide: Set<unknown> = s;
  wide.add("a");
  let text = "";
  for (const v of wide) text += typeof v;
  return text;
}

export async function asyncSet(seed: number): Promise<string> {
  return await awaited(seed);
}
