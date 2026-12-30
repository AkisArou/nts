// A combinator reads a `Set`, a `Map`'s keys and values, and a string as it
// reads an array: every element first, in order.

const later = async (value: number, turns: number): Promise<number> => {
  for (let turn = 0; turn < turns; turn++) await Promise.resolve();
  return value;
};

export async function allOfASet(n: number): Promise<string> {
  const jobs = new Set([later(n, 3), later(n + 1, 1), later(n + 2, 0)]);
  return (await Promise.all(jobs)).join(",");
}

export async function allOfValues(n: number): Promise<string> {
  const jobs = new Map<string, Promise<number>>();
  for (let at = 0; at < (n & 7); at++) jobs.set(`job ${at}`, later(at * 10, (n & 7) - at));
  const values = await Promise.all(jobs.values());
  const names = await Promise.all(jobs.keys());
  return `${values.join(",")} of ${names.join(",")}`;
}

export async function raceOfASet(n: number): Promise<number> {
  return Promise.race(new Set([later(n, 5), later(-n, 1)]));
}

export async function allOfText(n: number): Promise<string> {
  const units = await Promise.all(`${n}\u{1F600}é`);
  return `${units.length} ${units.join("|")}`;
}

export async function allOfAnArray(n: number): Promise<number> {
  const values = await Promise.all([later(n, 3), later(n + 1, 1)]);
  return values[0] + values[1];
}
