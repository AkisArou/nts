type Reader = (name: string) => number[];
type IndexedReader = (index: number) => number[];
type FlagReader = (flag: boolean) => number[];

let data: number[];
let indexedData: number[];
let carrierData: number[];

export function publish(): void {
  data = [10, 11];
  indexedData = [20, 21, 22];
  carrierData = [30, 31, 32, 33];
}

export function resize(xs: number[], n: number): number {
  xs.push(Math.pow(n, 0.5));
  return xs.length;
}

export function read(which: boolean): () => unknown {
  const inner: Reader = (name: string) => data;
  const alternative: Reader = (name: string) => [5];
  const reader = which ? inner : alternative;
  if (reader("test").length === 0) return () => alternative;
  return () => reader;
}

export function readAny(which: boolean): () => any {
  const inner: IndexedReader = (index: number) => indexedData;
  const alternative: IndexedReader = (index: number) => [6];
  const reader = which ? inner : alternative;
  if (reader(0).length === 0) return () => alternative;
  return () => reader;
}

interface Carrier {
  readonly run: () => unknown;
}

class ArrayCarrier implements Carrier {
  readonly run: () => FlagReader;

  constructor(run: () => FlagReader) {
    this.run = run;
  }
}

class ScalarCarrier implements Carrier {
  readonly run: () => number;

  constructor(run: () => number) {
    this.run = run;
  }
}

export function readCarrier(which: boolean): () => Carrier {
  const reader: FlagReader = (flag: boolean) => carrierData;
  const array = new ArrayCarrier(() => reader);
  const scalar = new ScalarCarrier(() => 7);
  const carrier: Carrier = which ? array : scalar;
  return () => carrier;
}
