export const COUNT = 42;
export const DOUBLE = COUNT * 2;
export const READY = true;
export const ABSENT = null;

export function bump(n: number): number {
  return n + COUNT;
}
