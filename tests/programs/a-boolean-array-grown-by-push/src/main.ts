// `push` onto an array of booleans. Its slot is one byte, and no runtime
// helper family is written for it: each element is a checked store at the
// current length, which grows the array by one, the store `xs[xs.length] = v`
// already is. Each push answers the new length, its arguments are evaluated
// before any of them is stored, and a spread appends the elements its source
// had when the argument was read. The control is the same program over an
// array of numbers, whose push is the runtime's own helper.

function describe(xs: boolean[]): string {
  let text = "";
  for (const x of xs) text += x ? "1" : "0";
  return text + ":" + xs.length;
}

export function pushes(seed: number): string {
  const flags: boolean[] = [];
  let lengths = "";
  for (let i = 0; i < 40; i++) lengths += flags.push((i * seed) % 3 === 0) + ",";
  lengths += flags.push() + ",";
  lengths += flags.push(true, false, flags.length > 40) + ",";
  return describe(flags) + ";" + lengths;
}

export function pushesControl(seed: number): string {
  const values: number[] = [];
  let lengths = "";
  for (let i = 0; i < 40; i++) lengths += values.push((i * seed) % 3 === 0 ? 1 : 0) + ",";
  lengths += values.push() + ",";
  lengths += values.push(1, 0, values.length > 40 ? 1 : 0) + ",";
  let text = "";
  for (const x of values) text += x === 1 ? "1" : "0";
  return text + ":" + values.length + ";" + lengths;
}

/** The arguments are read before the first store: each sees the old length. */
export function argumentOrder(): string {
  const flags: boolean[] = [true];
  const length = flags.push(flags.length === 1, flags.length === 1, flags.length === 2);
  return describe(flags) + ";" + length;
}

/** A spread of the array itself appends what it held when it was read. */
export function selfSpread(): string {
  const flags: boolean[] = [true, false];
  const length = flags.push(...flags, false);
  return describe(flags) + ";" + length;
}

export function selfSpreadControl(): string {
  const values: number[] = [1, 0];
  const length = values.push(...values, 0);
  let text = "";
  for (const x of values) text += x === 1 ? "1" : "0";
  return text + ":" + values.length + ";" + length;
}

/** An array built by pushes reads back as booleans, by index. */
export function readBack(seed: number): string {
  const owns: boolean[] = [];
  for (let i = 0; i < 4; i++) owns.push(i % 2 === 0 || seed > i);
  return describe(owns) + ";" + owns[0] + owns[1] + owns[3];
}
