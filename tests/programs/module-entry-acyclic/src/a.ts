// The sole difference from module-entry-cycle is the local seed function.
function seed(n: number): number {
  return n + 1;
}

export const ready: number = seed(40);

export function onlyInDependency(n: number): number {
  return n - 1;
}
