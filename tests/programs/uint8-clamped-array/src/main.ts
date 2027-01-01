export function converts(seed: number): string {
  const values = [NaN, -0.5, 1.5, 2.5, 256, -1, seed];
  const made = new Uint8ClampedArray(values);
  const bytes = new Uint8ClampedArray(7);
  for (let i = 0; i < bytes.length; i++) bytes[i] = values[i]!;
  return `${made.join()} / ${bytes.join()}`;
}

export function windows(seed: number): string {
  const backing = new ArrayBuffer(8);
  const view = new Uint8ClampedArray(backing, 2, 4);
  view.fill(2.5);
  view.set([256, -1], 1);
  const shared = view.subarray(1, 3);
  const copied = view.slice(1, 3);
  shared[0] = seed;
  view.set(copied, 2);
  return `${view.byteOffset}/${view.byteLength}: ${view.join()} / ${shared.join()} / ${copied.join()}`;
}

export function callbacks(seed: number): string {
  const values = new Uint8ClampedArray([seed, 2, 3, 250]);
  const mapped = values.map(value => value + 1.5);
  const filtered = mapped.filter(value => value > 2);
  let seen = 0;
  filtered.forEach((value, index) => { seen += value * (index + 1); });
  const sum = filtered.reduce((total, value) => total + value, 0);
  return `${mapped.join()} / ${filtered.join()} / ${seen} / ${sum}`;
}

export function byteStore(seed: number): number {
  const view = new Uint8ClampedArray(1);
  view[0] = seed & 255;
  return view[0]!;
}

export function identity(seed: number): string {
  const view = new Uint8ClampedArray([seed]);
  return `${view instanceof Uint8ClampedArray} / ${view instanceof Uint8Array}`;
}

function writeEither(view: Uint8Array | Uint8ClampedArray, value: number): number {
  view[0] = value;
  return view[0]!;
}

export function twoKinds(seed: number): string {
  const ordinary = new Uint8Array(1);
  const clamped = new Uint8ClampedArray(1);
  return `${writeEither(ordinary, seed + 2.5)} / ${writeEither(clamped, seed + 2.5)}`;
}
