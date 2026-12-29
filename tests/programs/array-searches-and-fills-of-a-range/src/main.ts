// `indexOf`, `lastIndexOf` and `includes` from an index, and `fill` between two,
// over numbers, booleans, strings, objects and tagged values. The index is an
// integer, NaN is 0, and a negative one counts from the end and stops at the
// start, except in `lastIndexOf`, which then finds nothing. The control asks the
// same of the whole array.

const froms = [0, 1, 2.9, -1, -0.5, -9, 9, NaN, Infinity, -Infinity];

export function numbers(seed: number): string {
  const xs = [seed & 3, NaN, 1, seed & 3, 2];
  let out = "";
  for (const from of froms) {
    out += `${xs.indexOf(seed & 3, from)} ${xs.lastIndexOf(seed & 3, from)} ${xs.includes(NaN, from)};`;
  }
  return `${out} ${Object.is(xs.indexOf(seed & 3, -0.5), -0)}`;
}

export function strings(seed: number): string {
  const xs = [`a${seed & 1}`, "b", `a${seed & 1}`];
  let out = "";
  for (const from of froms) {
    out += `${xs.indexOf(`a${seed & 1}`, from)} ${xs.lastIndexOf(`a${seed & 1}`, from)} ${xs.includes("b", from)};`;
  }
  return out;
}

export function others(seed: number): string {
  const flags = [true, (seed & 1) === 1, false];
  const held = { seed };
  const objects = [held, { seed }, held];
  const mixed: (number | string)[] = [seed & 1, "x", seed & 1];
  return `${flags.indexOf(true, 1)} ${flags.includes(true, 1)} ${objects.indexOf(held, 1)} ${objects.lastIndexOf(held, 1)} ${mixed.indexOf(seed & 1, 1)} ${mixed.lastIndexOf("x", 0)}`;
}

export function filled(seed: number): string {
  let out = "";
  for (const from of froms) {
    out += `${[1, 2, 3].fill(seed, from)}/${[1, 2, 3].fill(seed, 0, from)};`;
  }
  const words = ["a", "b", "c"].fill(`w${seed & 3}`, 1);
  const flags = [true, true, true].fill((seed & 1) === 1, -2, -1);
  const mixed: (number | string)[] = [1, "b", 3];
  const same = mixed.fill(`m${seed & 3}`, 1, 2) === mixed;
  return `${out} ${words} ${flags} ${mixed} ${same}`;
}
