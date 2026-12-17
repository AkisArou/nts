export function next(n: number): number {
  Promise.resolve("queued by a case").then((value) => console.log(value));
  return n + 1;
}
