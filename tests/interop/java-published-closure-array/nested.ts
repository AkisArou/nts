type Reader = (name: string) => number[];
type FieldReader = (index: number) => number[];

class Holder {
  readonly read: FieldReader;

  constructor(read: FieldReader) {
    this.read = read;
  }
}

let data: number[];
let fieldData: number[];

export function publish(): void {
  data = [10, 11];
  fieldData = [20, 21, 22];
}

export function read(which: boolean): () => Reader {
  const inner: Reader = (name: string) => data;
  const alternative: Reader = (name: string) => [5];
  const reader = which ? inner : alternative;
  if (reader("test").length === 0) return () => alternative;
  return () => reader;
}

// FieldReader appears on the surface only through the result of the closure.
export function readHolder(which: boolean): () => Holder {
  const inner: FieldReader = (index: number) => fieldData;
  const alternative: FieldReader = (index: number) => [6];
  const reader = which ? inner : alternative;
  if (reader(0).length === 0) return () => new Holder(alternative);
  return () => new Holder(reader);
}

export function resize(xs: number[], n: number): number {
  xs.push(Math.pow(n, 0.5));
  return xs.length;
}
