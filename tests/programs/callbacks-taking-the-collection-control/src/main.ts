// The same walks as `callbacks-taking-the-collection`, each reading the
// collection by the name it was declared with.

export function totals(seed: number): number {
  const values = [seed, seed + 1, seed + 2];
  let total = 0;
  values.forEach((value, at) => {
    total = total + value * at + values.length;
  });
  return total;
}

export function owner(seed: number): string {
  const values = [`a${seed & 3}`, `b${seed & 7}`, "c"];
  const next = values.map((value, at) => value + values[(at + 1) % values.length]);
  const last = values.filter((value, at) => values.indexOf(value) === at);
  const joined = values.reduce((sum, value, at) => `${sum}${value}/${values.length - at}`, "");
  return `${next} ${last} ${joined} ${values.some((_, at) => values[at] === "c")}`;
}

export function grows(seed: number): string {
  const values = [seed & 1, seed & 3];
  values.forEach((value, at) => {
    if (at < 2) values.push(value + 10);
  });
  return `${values} ${values.findIndex((value) => value === values[values.length - 1])}`;
}

export function tables(seed: number): string {
  const scores = new Map<string, number>([["a", seed & 7], ["b", seed & 3]]);
  let out = "";
  scores.forEach((value, key) => {
    if (key === "a") scores.set("c", value + 1);
    out += `${key}${value}/${scores.size};`;
  });
  const seen = new Set<number>([seed & 3, 9]);
  seen.forEach((value) => {
    if (value === 9) seen.delete(9);
    out += `${seen.size}`;
  });
  return out;
}
