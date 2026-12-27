// expect: whose representation is unknown

export function functions(n: number): number {
  const values: (() => number)[] = [() => n];
  const wide: Function[] = values;
  return wide.length + n;
}

export function boxedStrings(n: number): number {
  const values: string[] = ["a", "b"];
  const wide: String[] = values;
  return wide.length + n;
}

export function emptyElements(n: number): number {
  const values: [][] = [[]];
  const wide: never[][] = values;
  return wide.length + n;
}

type ReadonlyObjects = readonly Object[];

export function readonlyAlias(n: number): number {
  const values: string[] = ["a", "b"];
  const wide: ReadonlyObjects = values;
  return wide.length + n;
}

export function control(n: number): number {
  const values: string[] = ["a", "b"];
  const alias: readonly string[] = values;
  return alias.length + n;
}
