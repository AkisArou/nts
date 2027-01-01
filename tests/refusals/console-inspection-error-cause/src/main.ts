// expect: console inspection of hidden `Error.cause` without its managed layout

export function probe(n: number): number {
  const error = new Error("outer", { cause: 1 });
  console.log(error);
  return n;
}

export function control(n: number): number {
  const error = new Error("outer", { cause: 1 });
  console.log(error.message);
  return n;
}
