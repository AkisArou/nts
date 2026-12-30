// expect: nothing refused -- FIXED, kept as a guard
export function control(): string {
  return String("/a/");
}

export function subject(): string {
  return String(/a/);
}
