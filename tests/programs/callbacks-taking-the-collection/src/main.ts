// The last argument a collection's callback is passed is the collection itself,
// and it is the same one: a body may read it, write it, and compare it. A
// callback may also name none of its arguments. The control reads the
// collection by its own name instead.

export function totals(seed: number): number {
  const values = [seed, seed + 1, seed + 2];
  let total = 0;
  values.forEach((value, at, all) => {
    total = total + value * at + all.length;
  });
  return total;
}

export function owner(seed: number): string {
  const values = [`a${seed & 3}`, `b${seed & 7}`, "c"];
  const next = values.map((value, at, all) => value + all[(at + 1) % all.length]);
  const last = values.filter((value, at, all) => all.indexOf(value) === at && all === values);
  const joined = values.reduce((sum, value, at, all) => `${sum}${value}/${all.length - at}`, "");
  return `${next} ${last} ${joined} ${values.some((_, at, all) => all[at] === "c")}`;
}

export function grows(seed: number): string {
  const values = [seed & 1, seed & 3];
  values.forEach((value, at, all) => {
    if (at < 2) all.push(value + 10);
  });
  return `${values} ${values.findIndex((value, at, all) => value === all[all.length - 1])}`;
}

export function tables(seed: number): string {
  const scores = new Map<string, number>([["a", seed & 7], ["b", seed & 3]]);
  let out = "";
  scores.forEach((value, key, all) => {
    if (key === "a") all.set("c", value + 1);
    out += `${key}${value}/${all.size};`;
  });
  const seen = new Set<number>([seed & 3, 9]);
  seen.forEach((value, key, all) => {
    if (value === 9) all.delete(9);
    out += `${value === key}${all.size}${all === seen}`;
  });
  return out;
}

export function unread(seed: number): string {
  const values = [seed, seed + 1];
  let calls = 0;
  values.forEach(() => {
    calls++;
  });
  new Set(values).forEach(() => {
    calls += 10;
  });
  return `${calls} ${values.map(() => calls)} ${values.filter(() => true)} ${values.reduce(() => 7, 0)}`;
}
