export function lengths(seed: number): string {
  const view = new BigUint64Array(2);
  let negative = "";
  try {
    new BigUint64Array(-1 - (seed & 3));
  } catch (error) {
    negative = (error as Error).name;
  }
  return `${view.length}/${view.byteLength}: ${view[0]} / ${negative}`;
}

export function converts(seed: number): string {
  const values = [BigInt(seed | 0), -1n, 0x8000000000000000n, 0xffffffffffffffffn, 0x10000000000000007n];
  const made = new BigUint64Array(values);
  const explicit = new BigUint64Array(5);
  for (let i = 0; i < explicit.length; i++) explicit[i] = values[i]!;
  return `${made.join()} / ${explicit.join("💡")}`;
}

export function windows(seed: number): string {
  const backing = new ArrayBuffer(48);
  const view = new BigUint64Array(backing, 8, 5);
  view.fill(-1n, 1, -1);
  view.set([0x8000000000000000n, 0xffffffffffffffffn], 2);
  const shared = view.subarray(1, 4);
  const copied = view.slice(1, 4);
  shared[0] = BigInt(seed | 0);
  view.set(copied, 2);
  view.set(view.subarray(0, 3), 1);
  return `${view.byteOffset}/${view.byteLength}: ${view.join()} / ${shared.join()} / ${copied.join()}`;
}

export function callbacks(seed: number): string {
  const values = new BigUint64Array([BigInt(seed | 0), 2n, 3n, 250n]);
  const mapped = values.map(value => value + 1n);
  const filtered = mapped.filter(value => value > 2n);
  let seen = 0n;
  filtered.forEach((value, index) => { seen += value * BigInt(index + 1); });
  const sum = filtered.reduce((total, value) => total + value, 0n);
  return `${mapped.join()} / ${filtered.join()} / ${seen} / ${sum}`;
}

export function reorder(seed: number): string {
  const values = new BigUint64Array([0xffffffffffffffffn, BigInt(seed | 0), 0x8000000000000000n, 2n]);
  const reversed = values.toReversed();
  const sorted = values.toSorted();
  const descending = values.toSorted((left, right) => left > right ? -1 : left < right ? 1 : 0);
  values.reverse();
  return `${values.join()} / ${reversed.join()} / ${sorted.join()} / ${descending.join()}`;
}

export function find(seed: number): string {
  const values = new BigUint64Array([0xffffffffffffffffn, BigInt(seed | 0), 0x8000000000000000n, 2n]);
  return `${values.includes(2n)} / ${values.indexOf(0x8000000000000000n)} / ${values.at(1)} / ${values.at(10)}`;
}

export function dataView(seed: number): string {
  const data = new DataView(new ArrayBuffer(17));
  data.setBigUint64(1, BigInt(seed | 0) + 0x8000000000000000n, true);
  data.setBigInt64(9, -1n);
  return `${data.getBigInt64(1, true)} / ${data.getBigUint64(1, true)} / ${data.getBigUint64(9)} / ${data.getUint8(9)}`;
}


export function mixedViews(seed: number): string {
  const view = new BigUint64Array([BigInt(seed | 0), -1n, 0x8000000000000000n, 7n]);
  const other = new BigInt64Array(view.buffer);
  const snapshot = new BigUint64Array(other);
  view.set(other.subarray(0, 3), 1);
  return `${view instanceof BigUint64Array} / ${view instanceof BigInt64Array} / ${view.join()} / ${other.join()} / ${snapshot.join()}`;
}

export function packedStore(seed: number): number {
  const source = new BigUint64Array(1);
  const target = new BigUint64Array(1);
  const input = new Uint8Array(source.buffer);
  const output = new Uint8Array(target.buffer);
  input[0] = seed & 255;
  target[0] = source[0]!;
  return output[0]!;
}

export function floatAlias(seed: number): string {
  const view = new BigUint64Array(1);
  const floats = new Float64Array(view.buffer);
  floats[0] = 1;
  const before = view[0]!;
  view[0] = 0x3ff0000000000000n + BigInt(seed & 255);
  return `${before} / ${floats[0]}`;
}
