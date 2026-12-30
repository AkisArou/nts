// expect: emit-c --napi -> calls exports.captured(17) === "own17"
// control: exports.control(17) === "own17"
// The literal stores the hook in a field when it captures n. A template
// invokes that closure with the string hint. The control appends n after
// invoking a hook with no captures.
export function captured(n: number): string {
  const shown = { toString(): string { return "own" + n; } };
  return `${shown}`;
}

export function control(n: number): string {
  const shown = { toString(): string { return "own"; } };
  return `${shown}` + n;
}
