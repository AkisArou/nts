// **A slot typed `number[] | string | null` is believed, unless something of no
// type was put in one.** Then its read is checked, and an array of the slots it
// says is still the answer. Each function here keeps arrays of both kinds, so
// that what is read has to be told apart, and gives a slot an array of the kind
// it says by a way that says nothing of it.
//
//   field, rows, dictionary, guarded   an `any` or `unknown` between the two
//   covariant, inherited               a wider name of the same slot
//   typed                              no conversion at all: nothing is checked
//
// The same ways with an array of the other kind stop by name:
// `tests/outcomes/an-any-in-a-slot-that-says-another-array`.
type Numbers = number[] | string | null;
type Strings = string[] | number | null;
type Either = Numbers | string[];

class Slot {
  value: Numbers = null;
}

class Names {
  value: Strings = null;
}

function second(v: Numbers): string {
  return Array.isArray(v) ? `${v.length} ${v[1]! + 1}` : String(v);
}

function name(v: Strings): string {
  return Array.isArray(v) ? `${v.length} ${v[1]!.length}` : String(v);
}

function names(n: number): string {
  const kept = new Names();
  kept.value = n > 0 ? ["a", "bc"] : n;
  return name(kept.value);
}

export function field(n: number): string {
  const kept = new Slot();
  const given: any = n > 1 ? [n, 2] : n > 0 ? [n, n, 3] : "none";
  kept.value = given;
  return `${second(kept.value)} ${names(n)}`;
}

export function rows(n: number): string {
  const given: any[] = [];
  given.push([n, 2], null, "x");
  const typed: Numbers[] = given;
  let text = "";
  for (const row of typed) text += `${second(row)} `;
  return `${text}${names(n)}`;
}

export function dictionary(n: number): string {
  const given: Record<string, any> = {};
  given["a"] = [n, 2, 3];
  given["b"] = null;
  const typed = given as Record<string, Numbers>;
  return `${second(typed["a"]!)} ${second(typed["b"]!)} ${names(n)}`;
}

function isNumbers(v: unknown): v is Numbers {
  return v === null || typeof v === "string" || (Array.isArray(v) && typeof v[0] === "number");
}

export function guarded(n: number): string {
  const kept = new Map<string, unknown>();
  kept.set("a", [n, 2]);
  kept.set("b", ["x", "yz"]);
  const a = kept.get("a");
  const b = kept.get("b");
  return `${isNumbers(a) ? second(a) : "other"} ${isNumbers(b) ? second(b) : "other"} ${names(n)}`;
}

function put(slots: Either[], n: number): void {
  slots[0] = [n, 7];
}

export function covariant(n: number): string {
  const slots: Numbers[] = [null, [n, 2]];
  put(slots, n);
  return `${second(slots[0]!)} ${second(slots[1]!)} ${names(n)}`;
}

class Base {
  take(v: Either): string {
    return Array.isArray(v) ? "base" : String(v);
  }
}

class Sub extends Base {
  take(v: Numbers): string {
    return second(v);
  }
}

export function inherited(n: number): string {
  const both: Base[] = [new Base(), new Sub()];
  return `${both[0]!.take(["a", "b"])} ${both[1]!.take([n, 2])} ${names(n)}`;
}

export function typed(n: number): string {
  const kept = new Slot();
  kept.value = n > 0 ? [n, 2] : "none";
  const numbers: Record<string, Numbers> = { a: [n, 4] };
  const pair: [Numbers, Strings] = [[n, 5], ["a", "bcd"]];
  return `${second(kept.value)} ${second(numbers["a"]!)} ${second(pair[0])} ${name(pair[1])} ${names(n)}`;
}
