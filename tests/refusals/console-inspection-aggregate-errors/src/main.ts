// expect: console inspection of hidden `AggregateError.errors` without its managed layout

export function probe(n: number): number {
  const error = new AggregateError([1], "outer");
  console.log(error);
  return n;
}

export function control(n: number): number {
  const error = new AggregateError([1], "outer");
  console.log(error.message);
  return n;
}
