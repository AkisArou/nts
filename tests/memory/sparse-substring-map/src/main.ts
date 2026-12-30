// The Map lives across producer calls. Each input contributes one short,
// distinct key, so retaining the input would accumulate across calls.
function countKey(counts: Map<string, number>, index: number): void {
  const prefix = `${index}:sparse-map-key`;
  const input = prefix + "x".repeat(131072);
  for (let i = 0; i < 2; i++) {
    const key = input.substring(0, prefix.length);
    const previous = counts.get(key);
    if (previous) counts.set(key, previous + 1);
    else counts.set(key, 1);
  }
}

export function work(n: number): number {
  const counts = new Map<string, number>();
  for (let i = 0; i < 24 + n; i++) countKey(counts, i);
  counts.delete("0:sparse-map-key");
  let answer = 0;
  for (const [key, count] of counts) {
    answer = answer * 3 + key.length * count;
  }
  return answer;
}
