// `array-splice-inserts` without the inserting call: each run is removed by
// `splice(start, count)` and nothing is put in its place.

interface Held {
  readonly name: string;
}

const starts = [0, 2, -1, 9, -9];

export function numbers(seed: number): string {
  let out = "";
  for (const start of starts) {
    const xs = [seed, seed + 1, seed + 2, seed + 3];
    const gone = xs.splice(start, seed & 3);
    out += `${gone}|${xs};`;
  }
  return out;
}

export function booleans(seed: number): string {
  const xs = [(seed & 1) === 1, true, false];
  const gone = xs.splice(1, 1);
  return `${gone} ${xs}`;
}

export function strings(seed: number): string {
  let out = "";
  for (const start of starts) {
    const xs = [`a${seed}`, `b${seed}`, `c${seed}`];
    const gone = xs.splice(start, seed & 1);
    out += `${gone}|${xs};`;
  }
  return out;
}

export function objects(seed: number): string {
  const xs: Held[] = [{ name: `a${seed}` }, { name: "b" }];
  const kept = xs[0];
  const gone = xs.splice(0, 1);
  return `${gone[0] === kept} ${gone.length} ${xs.map((x) => x.name)}`;
}

export function values(seed: number): string {
  const xs: (number | string)[] = [seed, `s${seed & 3}`, seed + 1];
  const gone = xs.splice(-2, seed & 1);
  return `${gone}|${xs}`;
}

export function itself(seed: number): string {
  const xs = [seed, seed + 1];
  xs.push(xs.length, xs[0]);
  return `${xs}`;
}

export function joined(seed: number): string {
  const xs = [`a${seed}`];
  const several = xs.concat(["b", `c${seed & 3}`, "d", "e"]);
  const more = [seed].concat([seed + 1, seed + 2, seed + 3, seed + 4]);
  return `${xs} ${several} ${more}`;
}
