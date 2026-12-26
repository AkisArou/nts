type Entry = { score: number };

function build(seed: number, stop: number): number {
  const entries = new Array<Entry>(4);
  for (let i = 0; i < entries.length; i++) {
    if (i === stop && i > 1) return entries[1].score;
    let score = seed + i;
    if (i === 1) score += 10;
    entries[i] = { score };
  }
  return entries[3].score;
}

export function work(iterations: number): number {
  const complete = build(iterations, -1);
  const stopped = build(iterations, 2);
  return complete + stopped === 2 * iterations + 14 ? 1 : 0;
}
