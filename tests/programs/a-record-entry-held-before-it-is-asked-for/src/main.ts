// `const held = counts[key]; if (held === undefined) ...`: the checker calls the
// entry of a `Record<string, number>` a number, and a missing key is
// `undefined`. The name holds what the read answered, and each use of the name
// takes it (`hir/lower/claimed_reads.rs`).
//
// The control asks the read itself.

const words = ["a", "b", "a", "c", "b", "a"];

export function control(n: number): string {
  const counts: Record<string, number> = {};
  for (const word of words) {
    if (counts[word] === undefined) counts[word] = n;
    counts[word] += 1;
  }
  return JSON.stringify(counts);
}

export function counted(n: number): string {
  const counts: Record<string, number> = {};
  for (const word of words) {
    const held = counts[word];
    if (held === undefined) counts[word] = n;
    else counts[word] = held + 1;
  }
  return JSON.stringify(counts);
}

export function described(n: number): string {
  const flags: Record<string, boolean> = { yes: true, no: n < 0 };
  let text = "";
  for (const key of ["yes", "no", "neither"]) {
    const flag = flags[key];
    text += typeof flag + (flag ? "+" : "-") + (flag == null ? "absent" : String(flag)) + ";";
  }
  return text;
}

export function gathered(n: number): string {
  const totals: Record<string, number> = { a: n };
  const found: { total: number }[] = [];
  let sum = 0;
  for (const key of ["a", "b"]) {
    const total = totals[key];
    if (total !== undefined) found.push({ total });
    sum += total * 2;
  }
  return `${found.length} ${found[0].total} ${sum}`;
}

console.log(control(1));
console.log(counted(1));
console.log(described(1));
console.log(gathered(4));
