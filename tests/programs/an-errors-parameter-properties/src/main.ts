// The parameter properties of a class of errors come before its other fields,
// and a `name` the constructor assigns after them.
//
// The control has no parameter property.

class Parameters extends Error {
  label = "p";

  constructor(
    readonly first: number,
    second: number,
  ) {
    super(`${second}`);
    this.name = "Parameters";
  }
}

class Plain extends Error {
  label = "p";

  constructor(second: number) {
    super(`${second}`);
    this.name = "Plain";
  }
}

export function control(n: number): string {
  return Object.keys(new Plain(n)).join();
}

export function parameters(n: number): string {
  const error = new Parameters(n, n);
  return `${Object.keys(error).join()} ${JSON.stringify(error)}`;
}

for (const n of [0, 3]) {
  console.log(control(n));
  console.log(parameters(n));
}
