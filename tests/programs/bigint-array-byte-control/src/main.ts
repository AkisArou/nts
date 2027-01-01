export function lengths(seed: number): string {
  const view = new Uint8Array(2);
  let negative = "";
  try {
    new Uint8Array(-1 - (seed & 3));
  } catch (error) {
    negative = (error as Error).name;
  }
  return `${view.length}/${view.byteLength}: ${view[0]} / ${negative}`;
}

export function converts(seed: number): string {
  const values = [(seed | 0), -1, 128, 255, 263];
  const made = new Uint8Array(values);
  const explicit = new Uint8Array(5);
  for (let i = 0; i < explicit.length; i++) explicit[i] = values[i]!;
  return `${made.join()} / ${explicit.join("💡")}`;
}

export function windows(seed: number): string {
  const backing = new ArrayBuffer(6);
  const view = new Uint8Array(backing, 1, 5);
  view.fill(-1, 1, -1);
  view.set([128, 255], 2);
  const shared = view.subarray(1, 4);
  const copied = view.slice(1, 4);
  shared[0] = (seed | 0);
  view.set(copied, 2);
  view.set(view.subarray(0, 3), 1);
  return `${view.byteOffset}/${view.byteLength}: ${view.join()} / ${shared.join()} / ${copied.join()}`;
}

export function callbacks(seed: number): string {
  const values = new Uint8Array([(seed | 0), 2, 3, 250]);
  const mapped = values.map(value => value + 1);
  const filtered = mapped.filter(value => value > 2);
  let seen = 0;
  filtered.forEach((value, index) => { seen += value * Number(index + 1); });
  const sum = filtered.reduce((total, value) => total + value, 0);
  return `${mapped.join()} / ${filtered.join()} / ${seen} / ${sum}`;
}

export function reorder(seed: number): string {
  const values = new Uint8Array([255, (seed | 0), 128, 2]);
  const reversed = values.toReversed();
  const sorted = values.toSorted();
  const descending = values.toSorted((left, right) => left > right ? -1 : left < right ? 1 : 0);
  values.reverse();
  return `${values.join()} / ${reversed.join()} / ${sorted.join()} / ${descending.join()}`;
}

export function find(seed: number): string {
  const values = new Uint8Array([255, (seed | 0), 128, 2]);
  return `${values.includes(2)} / ${values.indexOf(128)} / ${values.at(1)} / ${values.at(10)}`;
}

export function dataView(seed: number): string {
  const data = new DataView(new ArrayBuffer(17));
  data.setUint8(1, (seed | 0) + 128);
  data.setUint8(9, 255);
  return `${data.getInt8(1)} / ${data.getUint8(1)} / ${data.getUint8(9)} / ${data.getUint8(9)}`;
}


export function mixedViews(seed: number): string {
  const view = new Uint8Array([seed | 0, -1, 128, 7]);
  const other = new Int8Array(view.buffer);
  const snapshot = new Uint8Array(other);
  view.set(other.subarray(0, 3), 1);
  return `${view instanceof Uint8Array} / ${view instanceof Int8Array} / ${view.join()} / ${other.join()} / ${snapshot.join()}`;
}

export function packedStore(seed: number): number {
  const source = new Uint8Array(1);
  const target = new Uint8Array(1);
  const input = new Uint8Array(source.buffer);
  const output = new Uint8Array(target.buffer);
  input[0] = seed & 255;
  target[0] = source[0]!;
  return output[0]!;
}

export function floatAlias(seed: number): string {
  const view = new Uint8Array(8);
  const floats = new Float64Array(view.buffer);
  floats[0] = 1;
  const before = view[0]!;
  view[0] = seed & 255;
  return `${before} / ${floats[0]}`;
}
