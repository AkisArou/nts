class Named {
  readonly name: string;
  constructor(name: string) { this.name = name; }
}

// frame-array-fields builds the same array with direct element stores. The
// push helper keeps the same fields live, but RC cannot use that store to
// name a frame object's fields at their eventual release.
function names(n: number): string {
  const all: Named[] = [];
  all.push(new Named("p" + n));
  all.push(new Named("q" + n));
  return all.map((x) => x.name).join(",");
}

export function work(n: number): number {
  const result = names(n);
  return result === "p" + n + ",q" + n ? 1 : 0;
}
