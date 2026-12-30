// A typed array's methods over its elements: each is read as a number and
// stored back at the array's own width. The control calls the same methods on a
// `number[]` of the same values.

export function walks(seed: number): string {
  const bytes = new Uint8Array([seed, seed + 1, 250, 7]);
  const seen: string[] = [];
  bytes.forEach((value, index, owner) => {
    seen.push(`${index}:${value + 1}:${owner === bytes}`);
  });
  const total = bytes.reduce((sum, value) => sum + value, 0);
  const joined = bytes.reduceRight<string>((text, value) => `${text}${value};`, "");
  const largest = bytes.reduce((a, b) => (a > b ? a : b));
  return `${seen} ${total} ${joined} ${largest} ${bytes.some((value) => value > 249)} ${bytes.every((value) => value > 249)}`;
}

export function results(seed: number): string {
  const bytes = new Uint8Array([seed, 200, 100, 3]);
  const mapped = bytes.map((value) => value * 2 + 0.5);
  const kept = bytes.filter((value) => value > 99);
  const floats = new Float32Array([seed + 0.1, -0, NaN]).map((value) => value / 3);
  return `${mapped.join()} ${kept.join()} ${kept.length} ${mapped instanceof Uint8Array} ${floats.join()} ${Object.is(floats[1], -0)}`;
}

export function finds(seed: number): string {
  const shorts = new Int16Array([seed, -5, 9, -5]);
  const floats = new Float64Array([1, NaN, -0]);
  const found = `${shorts.find((value) => value < 0)} ${shorts.find((value) => value === 1000)} ${shorts.findLast((value) => value > 0)}`;
  const at = `${shorts.findIndex((value) => value === -5)} ${shorts.findLastIndex((value) => value === -5)}`;
  const search = `${shorts.indexOf(-5)} ${shorts.lastIndexOf(-5)} ${shorts.indexOf(-5, 2)} ${shorts.lastIndexOf(-5, -2)} ${shorts.includes(9)} ${shorts.includes(9, 3)}`;
  return `${found} ${at} ${search} ${floats.includes(NaN)} ${floats.indexOf(NaN)} ${floats.includes(0)} ${shorts.at(-1)} ${shorts.at(4)} ${shorts.at(1.9)}`;
}

export function orders(seed: number): string {
  const ints = new Int32Array([seed, 5, -3, 70000]);
  const back = ints.toReversed();
  const same = ints.reverse();
  const odd = new Uint16Array([1, 2, 3]).reverse();
  const swapped = ints.with(-1, 1.9);
  let error = "";
  try {
    ints.with(4, 0);
  } catch (caught) {
    error = caught instanceof RangeError ? "RangeError" : "other";
  }
  const down = ints.toSorted((a, b) => b - a);
  ints.sort((a, b) => a - b);
  return `${back.join()} ${same === ints} ${odd.join()} ${swapped.join()} ${error} ${down.join()} ${ints.join()} ${ints.BYTES_PER_ELEMENT}`;
}

// A callback that writes where the walk has not been yet, through the array
// itself and through a subarray of the same buffer. `find` answers the element
// the callback was given, not the one there afterwards.
export function writesDuringAWalk(seed: number): string {
  const ints = new Int32Array([seed, 2, 3, 4]);
  const tail = ints.subarray(2);
  const mapped = ints.map((value, index) => {
    if (index === 0) {
      ints[1] = 20;
      tail[0] = 30;
    }
    return value + 1;
  });
  const kept = ints.filter((value, index) => {
    ints[index] = 0;
    return value > 3;
  });
  const again = new Int32Array([seed, 7]);
  const found = again.find((value, index) => {
    again[index] = 99;
    return value === 7;
  });
  tail.reverse();
  tail[0] = 8;
  const sorted = ints.subarray(1).sort();
  return `${mapped.join()} ${kept.join()} ${found} ${again.join()} ${tail.join()} ${sorted.join()} ${ints.join()}`;
}

// The default order is by value: `-0` before `+0`, NaN last, and an unsigned
// element above every smaller one. The long arrays pass the runtime's short
// sort.
export function defaultOrder(seed: number): string {
  const floats = new Float32Array([0, NaN, seed, -0, -Infinity, Infinity, -1.5, NaN]).sort();
  const doubles = new Float64Array([1e-300, 0, -0, -1e300, NaN, -1]).toSorted();
  const signs = `${Object.is(floats[2], -0)} ${Object.is(floats[3], 0)} ${Object.is(doubles[2], -0)}`;
  const unsigned = new Uint32Array([4294967295, 1, 2147483648, seed]).sort();
  const bytes = new Uint8Array([300, -5, seed, 128]).sort();
  const signed = new Int8Array([127, -128, 0, -1]).sort();
  return `${floats.join()} ${doubles.join()} ${signs} ${unsigned.join()} ${bytes.join()} ${signed.join()}`;
}

// A second view observes the bits of equal NaNs and the sign of each zero.
export function defaultOrderBits(): string {
  const bits = new Uint32Array([0x7f800001, 0xffc00032, 0, 0x80000000, 0x7fc00033, 0x3f800000]);
  const floats = new Float32Array(bits.buffer);
  const sorted = new Uint32Array(floats.toSorted().buffer).join();
  floats.sort();
  const inPlace = bits.join();
  floats.reverse();
  return `${sorted} / ${inPlace} / ${bits.join()}`;
}

function scrambled(length: number, seed: number): number[] {
  const values: number[] = [];
  let state = seed + 1;
  for (let at = 0; at < length; at++) {
    state = (state * 48271 + 11) % 2147483647;
    values.push(state - 1073741823);
  }
  return values;
}

function digest(values: Float64Array): number {
  let sum = 0;
  for (const value of values) {
    sum = (sum * 31 + (value % 1000003)) % 1000003;
  }
  return sum;
}

// expect-ir: all: no call.extern(nts_view_out_of_bounds) in longOrders
export function longOrders(seed: number): string {
  const start = Math.abs(Math.trunc(seed)) % 1000;
  const values = scrambled(300, start || 1);
  const answers = [
    digest(new Float64Array(new Int8Array(values).sort().map((value) => value))),
    digest(new Float64Array(new Uint8Array(values).toSorted())),
    digest(new Float64Array(new Int16Array(values).sort())),
    digest(new Float64Array(new Uint16Array(values).toSorted())),
    digest(new Float64Array(new Int32Array(values).sort())),
    digest(new Float64Array(new Uint32Array(values).toSorted())),
    digest(new Float64Array(new Float32Array(values).sort())),
    digest(new Float64Array(values).map((value) => value / 7).toSorted()),
  ];
  return answers.join();
}

export function iterators(seed: number): string {
  const shorts = new Int16Array([seed, 40000, 3]);
  const parts: string[] = [];
  for (const key of shorts.keys()) {
    parts.push(`${key}`);
  }
  for (const value of shorts.values()) {
    parts.push(`${value}`);
  }
  for (const [index, value] of shorts.entries()) {
    parts.push(`${index}=${value}`);
  }
  return parts.join();
}

class Bytes extends Uint8Array {}

class UnusedSpecies extends Uint8Array {
  constructor(length: number) {
    super(length);
  }
}

// `map` and `filter` answer the receiver's own class; the copies in another
// order answer the built-in one.
export function classes(seed: number): string {
  const bytes = new Bytes([seed, 2, 3]);
  const mapped = bytes.map((value) => value + 1);
  const kept = bytes.filter((value) => value > 2);
  const back = bytes.toReversed();
  return `${mapped instanceof Bytes} ${mapped.join()} ${kept instanceof Bytes} ${kept.length} ${back instanceof Bytes} ${bytes.toSorted() instanceof Bytes} ${bytes.with(0, 1) instanceof Bytes}`;
}

// A callback that throws leaves the walk with its result half made, and a sort
// whose comparator throws has written nothing back.
export function throwsMidMap(n: number): string {
  const v = new Float32Array([1, 2, 3, n]);
  try {
    return v.map((x, i) => { if (i === 2) throw new Error(`at ${i}`); return x; }).join();
  } catch (e) { return (e as Error).message; }
}

export function throwsMidFilter(n: number): string {
  const v = new Int16Array([1, 2, 3, n]);
  try {
    return v.filter((x, i) => { if (i === 2) throw new Error(`at ${i}`); return x > 0; }).join();
  } catch (e) { return (e as Error).message; }
}

export function throwsInSort(n: number): string {
  const v = new Int16Array([3, 1, 2, n]);
  try { v.sort((a, b) => { if (a === 2) throw new Error("cmp"); return a - b; }); return v.join(); } catch (e) { return `${(e as Error).message} ${v.join()}`; }
}

export function empties(): string {
  const e = new Uint16Array(0);
  let error = "";
  try { e.reduce((a, b) => a + b); } catch (x) { error = x instanceof TypeError ? "TypeError" : "?"; }
  return `${e.map((x) => x).length} ${e.filter(() => true).length} ${e.find(() => true)} ${e.findIndex(() => true)} ${e.some(() => true)} ${e.every(() => false)} ${e.sort().length} ${e.reverse().length} ${e.at(0)} ${e.indexOf(0)} ${error} ${e.reduce((a, b) => a + b, 5)}`;
}

export function chained(n: number): number {
  return new Float64Array([n, 2, 3]).map((x) => x * x).filter((x) => x > 3).reduce((a, b) => a + b, 0);
}

export function indices(n: number): string {
  const v = new Int8Array([1, 2, 3, 2]);
  return `${v.at(-9)} ${v.at(NaN)} ${v.at(n)} ${v.indexOf(2, -2)} ${v.indexOf(2, -99)} ${v.indexOf(2, 99)} ${v.lastIndexOf(2, -99)} ${v.lastIndexOf(2, 0)} ${v.lastIndexOf(2, 99)} ${v.includes(1.5)} ${v.with(NaN, 300).join()} ${v.with(-4, -1).join()}`;
}

// A `number[]` with a hole makes every walk of numbers ask each slot whether it
// holds one. A typed array's walk asks nothing: it has no holes to pass over.
export function besideAnArrayWithAHole(seed: number): string {
  const wide: unknown[] = new Array(4);
  wide[0] = seed;
  wide[3] = 7;
  let visited = 0;
  (wide as number[]).forEach(() => {
    visited++;
  });
  const doubles = new Float64Array([seed, 2, 3]);
  const sum = doubles.reduce((total, value) => total + value);
  return `${visited} ${sum} ${doubles.map((value) => value + 1).join()} ${doubles.indexOf(3)} ${doubles.filter((value) => value > 1).length}`;
}

// The walk is an array's: each element read and stored at its own width, with
// no box, and no check, since `map`'s result was made with the receiver's
// length.

// expect-ir: all: no array.get.checked in unboxedWalks
// expect-ir: all: no array.set.checked in unboxedWalks
// expect-ir: all: no call.extern(nts_view_out_of_bounds) in unboxedWalks
// expect-ir: all: no instanceof in unboxedWalks
// expect-ir: c llvm: no erase in hot unboxedWalks
export function unboxedWalks(n: number): number {
  const signed = new Int32Array(n & 7).map((value, index) => value + index);
  const unsigned = new Uint8Array(n & 7).map((value, index) => value - index);
  const floats = new Float32Array(n & 7).map((value, index) => value + index * 0.5);
  return (
    signed.reduce((sum, value) => sum + value, 0) +
    unsigned.reduce((sum, value) => sum + value, 0) +
    floats.reduce((sum, value) => sum + value, 0)
  );
}
