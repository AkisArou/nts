// `array-searches-and-fills-of-a-range` with no index given: each search and each
// `fill` is of the whole array.

const froms = [0, 1, 2.9, -1, -0.5, -9, 9, NaN, Infinity, -Infinity];

export function numbers(seed: number): string {
  const xs = [seed & 3, NaN, 1, seed & 3, 2];
  let out = "";
  for (const from of froms) {
    out += `${xs.indexOf(seed & 3)} ${xs.lastIndexOf(seed & 3)} ${xs.includes(NaN)};`;
  }
  return `${out} ${Object.is(xs.indexOf(seed & 3), -0)}`;
}

export function strings(seed: number): string {
  const xs = [`a${seed & 1}`, "b", `a${seed & 1}`];
  let out = "";
  for (const from of froms) {
    out += `${xs.indexOf(`a${seed & 1}`)} ${xs.lastIndexOf(`a${seed & 1}`)} ${xs.includes("b")};`;
  }
  return out;
}

export function others(seed: number): string {
  const flags = [true, (seed & 1) === 1, false];
  const held = { seed };
  const objects = [held, { seed }, held];
  const mixed: (number | string)[] = [seed & 1, "x", seed & 1];
  return `${flags.indexOf(true)} ${flags.includes(true)} ${objects.indexOf(held)} ${objects.lastIndexOf(held)} ${mixed.indexOf(seed & 1)} ${mixed.lastIndexOf("x")}`;
}

export function filled(seed: number): string {
  let out = "";
  for (const from of froms) {
    out += `${[1, 2, 3].fill(seed)}/${[1, 2, 3].fill(seed)};`;
  }
  const words = ["a", "b", "c"].fill(`w${seed & 3}`);
  const flags = [true, true, true].fill((seed & 1) === 1);
  const mixed: (number | string)[] = [1, "b", 3];
  const same = mixed.fill(`m${seed & 3}`) === mixed;
  return `${out} ${words} ${flags} ${mixed} ${same}`;
}
