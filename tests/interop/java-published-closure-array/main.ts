type FieldReader = (index: number) => number[];
type ArgumentReader = (name: string) => number[];

interface Holder {
  readonly read: FieldReader;
}

let directData: number[];
let fieldData: number[];
let argumentData: number[];

export function publish(): void {
  directData = [10, 11];
  fieldData = [20, 21, 22];
  argumentData = [30];
}

export function read(): () => number[] {
  return () => directData;
}

export function readHolder(): Holder {
  return { read: (index: number) => fieldData };
}

// The erased return carries the instance. Its signature is part of the host
// surface through the parameter of accepts, with a different signature from
// both other published closures.
export function readArgument(): unknown {
  const reader: ArgumentReader = (name: string) => argumentData;
  return reader;
}

export function accepts(reader: ArgumentReader): boolean {
  return typeof reader === "function";
}

export function resize(xs: number[], n: number): number {
  xs.push(Math.pow(n, 0.5));
  return xs.length;
}
