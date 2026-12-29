// expect-ir: all: no call.extern(nts_to_index) in ofAParameter#whole
// expect-ir: all: no call.extern(nts_to_index) in ofAConstant
// expect-ir: all: no call.extern(nts_to_index) in ofALength
// expect-ir: all: no call.extern(nts_to_index) in ofAnArgumentsLength
// expect-ir: all: no call.extern(nts_to_index) in ofASum
// expect-ir: all: no call.extern(nts_to_index) in overABuffer
// expect-ir: all: no array.get.checked in ofAParameter#whole
// expect-ir: all: no array.get.checked in ofAnArgumentsLength
// expect-ir: all: no array.get.checked in ofAConstant
// expect-ir: all: no array.get.checked in ofALength
// expect-ir: all: no array.set.checked in ofALength
//
// `new Uint8Array(count)` converts its count by `ToIndex`, and a count already
// proved whole is its own index. So nothing is called, and the length of the
// array stays the value the loop is bounded by, which is what proves its reads
// in range. A count that may be a fraction keeps the call:
// tests/programs/a-typed-array-of-a-fractional-count.

export function ofAParameter(n: number): number {
  if (n < 0 || n > 1000 || n % 1 !== 0) {
    return -1;
  }
  const items = new Uint8Array(n);
  let sum = 0;
  for (let i = 0; i < n; i++) {
    sum += items[i]! + i;
  }
  return sum;
}

export function ofAConstant(seed: number): number {
  const items = new Uint8Array(64);
  items[0] = seed;
  let sum = 0;
  for (let i = 0; i < 64; i++) {
    sum += items[i]!;
  }
  return sum;
}

export function ofALength(seed: number): number {
  const values = [seed, 2, 3];
  const items = new Float64Array(values.length);
  let sum = 0;
  for (let i = 0; i < values.length; i++) {
    items[i] = values[i]!;
    sum += items[i]!;
  }
  return sum;
}

export function ofAnArgumentsLength(values: number[]): number {
  const items = new Int32Array(values.length);
  let sum = 0;
  for (let i = 0; i < values.length; i++) {
    sum += items[i]! + i;
  }
  return sum;
}

export function ofASum(n: number): number {
  const items = new Uint16Array((n & 7) + 1);
  let sum = 0;
  for (let i = 0; i < items.length; i++) {
    items[i] = i;
    sum += items[i]!;
  }
  return sum + items.length;
}

export function overABuffer(n: number): number {
  const items = new Uint16Array(new ArrayBuffer(16), 2 * (n & 1), n & 3);
  return items.length * 100 + items.byteOffset;
}
