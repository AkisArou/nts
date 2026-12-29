// The arithmetic of `a-number-array-seen-as-unknown` over arrays with one name.

export function readers(seed: number): string {
  const values: number[] = [seed, seed + 1, -0, NaN];
  return `${count(values)} ${values.length} ${values[1] + 1}`;
}

function count(items: readonly number[]): number {
  let numbers = 0;
  for (const item of items) if (typeof item === "number") numbers++;
  return numbers;
}

export function grown(seed: number): string {
  const values: number[] = [seed, seed + 1];
  values.push(7);
  const last = values.pop();
  const copy = values.slice(1);
  return `${last} ${values.length} ${copy.join()} ${values.indexOf(seed + 1)} ${values.includes(NaN)}`;
}

class Series {
  points: number[] = [];
  add(point: number): this {
    this.points.push(point);
    return this;
  }
  total(): number {
    return this.points.reduce((sum, point) => sum + point, 0);
  }
}

export function heldInAField(seed: number): string {
  const series = new Series().add(seed).add(2);
  series.points.push(3);
  return `${series.total()} ${count(series.points)}`;
}

// Nothing but numbers is stored, so the variables hold numbers.
const shared: number[] = [1, 2, 3];
const sharedWide: unknown[] = shared;
sharedWide[0] = 4;
sharedWide[1] = 7;
const first: number = shared[0];
const second: number = shared[1];
const third: number = shared[2];

export function kept(seed: number): string {
  const sum = third + seed;
  return `${typeof first} ${String(first)} ${first === null} ${typeof second} ${second} ${typeof third} ${sum}`;
}
