type Entry = { score: number };

function replace(seed: number): number {
  const entries = new Array<Entry>(3);
  for (let i = 0; i < entries.length; i++) {
    entries[i] = { score: seed + i };
  }
  for (let i = 0; i < entries.length; i++) {
    entries[i] = { score: seed + i + 10 };
  }
  return entries[2].score;
}

function failOnce(first: boolean): void {
  if (first) throw new Error("retry");
}

function retry(seed: number): Entry[] {
  const entries = new Array<Entry>(2);
  let first = true;
  for (let i = 0; i < entries.length;) {
    entries[i] = { score: seed + i + (first ? 10 : 20) };
    try {
      failOnce(first);
    } catch {
      first = false;
      continue;
    }
    i++;
  }
  return entries;
}

export function work(iterations: number): number {
  const replaced = replace(iterations);
  const retried = retry(iterations);
  return replaced + retried[0].score === 2 * iterations + 32 ? 1 : 0;
}
