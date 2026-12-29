// One array under two element types. TypeScript lets a `number[]` be an
// `unknown[]` too, and what the wide name writes the narrow one reads: as it is
// where any value will do, and as a number where it is one. The control keeps a
// `number[]` a `number[]`.

export function readers(seed: number): string {
  const values: number[] = [seed, seed + 1, -0, NaN];
  return `${count(values)} ${describe(values)} ${values.length} ${values[1] + 1}`;
}

function count(items: readonly unknown[]): number {
  let numbers = 0;
  for (const item of items) if (typeof item === "number") numbers++;
  return numbers;
}

function describe(items: unknown[]): string {
  return items.map((item) => `${typeof item}:${Object.is(item, -0) ? "-0" : String(item)}`).join();
}

export function written(seed: number): string {
  const values: number[] = [seed, seed + 1, seed + 2];
  const wide: (number | string)[] = values;
  wide[1] = `s${seed}`;
  const kinds: string[] = [];
  const seen: unknown[] = [];
  for (const value of values) {
    kinds.push(typeof value);
    seen.push(value);
  }
  values.forEach((value, at) => {
    seen.push(value, at);
  });
  return `${kinds} ${seen.join("|")} ${values[0] + values[2]} ${typeof values[1]} ${wide === values}`;
}

export function grown(seed: number): string {
  const values: number[] = [seed, seed + 1];
  append(values, `added${seed & 3}`);
  values.push(7);
  const last = values.pop();
  const copy: unknown[] = values.slice(1);
  return `${last} ${values.length} ${copy.join()} ${values.indexOf(seed + 1)} ${values.includes(NaN)}`;
}

function append(items: unknown[], extra: string): void {
  items.push(extra);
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
  const wide: unknown[] = series.points;
  wide.push(3);
  return `${series.total()} ${count(series.points)} ${wide.length}`;
}

export function flags(seed: number): string {
  const values: boolean[] = [seed > 0, (seed & 1) === 1];
  const wide: unknown[] = values;
  wide.push("no");
  const kinds = values.map((value) => typeof value);
  return `${kinds} ${values[0] ? 1 : 0} ${wide.at(-1)}`;
}

export function presence(seed: number): string {
  const values: number[] = [seed, seed + 1];
  const wide: unknown[] = values;
  wide[2] = undefined;
  const plain = [seed > 0, false];
  const held = [0, 1, 2, 3, 0.5, -1].map((at) => `${at in values}${Object.hasOwn(plain, at)}`);
  return `${held} ${values.indexOf(seed + 1)} ${typeof values[2]}`;
}

export function absences(seed: number): string {
  const values: number[] = [seed, seed + 1, 0];
  const plain: number[] = [seed, 0];
  const wide: unknown[] = values;
  wide[1] = undefined;
  wide[2] = null;
  const found: string[] = [];
  for (let at = 0; at < values.length; at++) {
    const value = values[at];
    found.push(`${value === undefined}${value !== undefined}${value === null}${value !== null}${value == null}${value != null}`);
  }
  return `${found} ${plain[0] === undefined} ${plain[1] != null} ${values[0] ? 1 : 0} ${values[1] ? 1 : 0}`;
}

// A variable at module scope keeps what it was given, as a local does.
const shared: number[] = [1, 2, 3];
const sharedWide: unknown[] = shared;
sharedWide[0] = null;
sharedWide[1] = "seven";
const first: number = shared[0];
const second: number = shared[1];
const third: number = shared[2];

export function kept(seed: number): string {
  const sum = third + seed;
  return `${typeof first} ${String(first)} ${first === null} ${typeof second} ${second} ${typeof third} ${sum}`;
}
