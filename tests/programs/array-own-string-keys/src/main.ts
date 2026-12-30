// A length store leaves holes when it grows by more than one. The occupied
// indices, including stored undefined, are each a separate string key.
const moduleArray: number[] = [3];
moduleArray.length = 3;
moduleArray[2] = 9;

export function keysOfAGrownModuleArray(n: number): string {
  return `${n}:${Object.keys(moduleArray).join(",")}:${moduleArray.length}`;
}

export function keysOfAGrownLocalArray(n: number): string {
  const values: number[] = [n];
  values.length = 4;
  values[3] = n + 1;
  return Object.keys(values).join(",");
}

interface HeldArray { values: number[]; }

export function keysReadBackThroughAField(n: number): string {
  const values: number[] = [n];
  const alias: HeldArray = { values };
  values.length = 4;
  values[3] = n + 1;
  return `${Object.keys(alias.values).join(",")}:${alias.values[3]}`;
}

export function keysOfAnAlreadyWideArray(n: number): string {
  const values: unknown[] = [n];
  values.length = 4;
  values[3] = n + 1;
  return Object.keys(values).join(",");
}

export function keysOfAShrunkArray(n: number): string {
  const values: number[] = [n, n + 1, n + 2];
  values.length = 2;
  return Object.keys(values).join(",");
}

export function keysWithUndefined(n: number): string {
  const values: (number | undefined)[] = [n, , undefined];
  return Object.keys(values).join(",");
}

export function keysOfAView(n: number): string {
  return Object.keys(new Uint8Array([n, n + 1])).join(",");
}
