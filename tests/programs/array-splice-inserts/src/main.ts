// `splice(start, count, ...items)` puts the items where the run it removes was,
// for every kind of slot: numbers, booleans, strings, objects and tagged values.
// A negative `start` counts from the length the call found, and either number
// clamps. `concat` of several arguments spreads the arrays among them. The
// control removes the same runs and inserts nothing.

interface Held {
  readonly name: string;
}

const starts = [0, 2, -1, 9, -9];

export function numbers(seed: number): string {
  let out = "";
  for (const start of starts) {
    const xs = [seed, seed + 1, seed + 2, seed + 3];
    const gone = xs.splice(start, seed & 3, seed * 2, seed * 3);
    out += `${gone}|${xs};`;
  }
  return out;
}

export function booleans(seed: number): string {
  const xs = [(seed & 1) === 1, true, false];
  const gone = xs.splice(1, 1, (seed & 2) === 2, (seed & 4) === 4, true);
  return `${gone} ${xs}`;
}

export function strings(seed: number): string {
  let out = "";
  for (const start of starts) {
    const xs = [`a${seed}`, `b${seed}`, `c${seed}`];
    const gone = xs.splice(start, seed & 1, `x${seed & 7}`);
    out += `${gone}|${xs};`;
  }
  return out;
}

export function objects(seed: number): string {
  const xs: Held[] = [{ name: `a${seed}` }, { name: "b" }];
  const kept = xs[0];
  const gone = xs.splice(0, 1, { name: `c${seed}` }, { name: "d" });
  return `${gone[0] === kept} ${gone.length} ${xs.map((x) => x.name)}`;
}

export function values(seed: number): string {
  const xs: (number | string)[] = [seed, `s${seed & 3}`, seed + 1];
  const gone = xs.splice(-2, seed & 1, `t${seed & 3}`, seed + 2);
  return `${gone}|${xs}`;
}

export function itself(seed: number): string {
  const xs = [seed, seed + 1];
  xs.splice(1, 0, xs.length, xs[0]);
  return `${xs}`;
}

export function joined(seed: number): string {
  const xs = [`a${seed}`];
  const several = xs.concat(["b", `c${seed & 3}`], "d", [], ["e"]);
  const more = [seed].concat(seed + 1, [seed + 2, seed + 3], [seed + 4]);
  return `${xs} ${several} ${more}`;
}
