// expect: whose `toString` is held in a field, which is called implicitly
// node calls the literal's own `toString`. One that captures a variable is a
// function value in a field, which the text of an object is not built from:
// "[object Object]" was printed. The control's captures nothing, so it is a
// method the conversion finds.
export function captured(n: number): string {
  const shown = { toString(): string { return "own" + n; } };
  return `${shown}`;
}

export function control(n: number): string {
  const shown = { toString(): string { return "own"; } };
  return `${shown}` + n;
}
