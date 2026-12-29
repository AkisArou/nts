// `map` answers an array as long as the one it walks, with a hole wherever that
// one has no element: at a hole of its own, and past the end of an array the
// callback made shorter. The result is a `number[]` all the same, whose slots
// hold values where a hole may be left in it. The control leaves none.

type Slot = number | undefined;

function there(values: readonly unknown[]): string {
  let shown = "";
  for (let at = 0; at < values.length; at++) shown += at in values ? "x" : ".";
  return shown;
}

function read(values: readonly Slot[]): string {
  let shown = "";
  for (let at = 0; at < values.length; at++) shown += `${values[at] === undefined},`;
  return shown;
}

export function overAHole(seed: number): string {
  const items: Slot[] = [, seed, undefined, , 3];
  let visits = "";
  const doubled = items.map((value, at) => {
    visits += at;
    return value === undefined ? 0 : value * 2;
  });
  return `${there(doubled)} ${read(doubled)} ${visits} ${doubled.length}`;
}

export function truthsOverAHole(seed: number): string {
  const items: Slot[] = [seed, , undefined];
  const known = items.map((value) => value === undefined);
  return `${there(known)} ${known.join("|")}`;
}

export function overItsResult(seed: number): string {
  const items: Slot[] = [seed, , 3];
  const once = items.map((value) => (value ?? 0) + 1);
  const twice = once.map((value) => value * 2);
  let seen = 0;
  twice.forEach(() => seen++);
  return `${there(twice)} ${twice.length} ${seen}`;
}

export function shortened(seed: number): number {
  const source = [10, 20, 30, 40];
  const mapped = source.map((value, at) => {
    if (at === 0 && seed > 0) source.length = 1;
    return value;
  });
  return mapped.length * 10 + source.length;
}

export function shortenedAndRead(seed: number): string {
  const source = [seed, 20, 30, 40];
  const mapped = source.map((value) => {
    source.pop();
    return value;
  });
  return `${there(mapped)} ${read(mapped)} ${mapped.length} ${source.length}`;
}

function drop(from: number[]): void {
  from.pop();
}

export function shortenedByACall(seed: number): string {
  const source = [seed, 20, 30, 40];
  const mapped = source.map((value) => {
    drop(source);
    return value + 1;
  });
  return `${there(mapped)} ${mapped.length}`;
}

export function walkedWhileShortened(seed: number): string {
  const source = [seed, 2, 3, 4, 5];
  let visits = 0;
  source.forEach(() => {
    visits++;
    source.pop();
  });
  const rest = [seed, 2, 3, 4, 5];
  const kept = rest.filter(() => rest.pop() !== undefined);
  const more = [seed, 2, 3, 4, 5];
  const sum = more.reduce((total) => total + (more.pop() ?? 0), 0);
  return `${visits} ${source.length} ${kept.length} ${sum}`;
}
