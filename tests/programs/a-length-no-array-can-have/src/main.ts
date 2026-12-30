// `new Array(-1)` throws a RangeError. The length the allocation after the test
// would have had is 4294967295, and the compiler reserved that many slots of
// its own to follow the array's elements, asked for 103 GB and stopped.
//
// The test itself is `length !== (length >>> 0)`. It was made on unsigned
// integers, where -1 is 4294967295, so the array was allocated.
//
// The control is the same call with a length an array can have.

type Value = number | string | undefined;

function outcome(run: () => number): string {
  try {
    return "length " + run();
  } catch (error) {
    return error instanceof RangeError ? "RangeError" : "another error";
  }
}

export function negative(n: number): string {
  return outcome(() => new Array<Value>(-1).length + n);
}

export function negativeNumbers(n: number): string {
  return outcome(() => new Array<number>(-1).length + n);
}

export function called(n: number): string {
  return outcome(() => Array<Value>(-7).length + n);
}

export function fraction(n: number): string {
  return outcome(() => new Array<Value>(1.5).length + n);
}

export function pastTheLargest(n: number): string {
  return outcome(() => new Array<Value>(4294967296).length + n);
}

export function view(n: number): string {
  return outcome(() => new Float64Array(-1).length + n);
}

export function repeated(n: number): string {
  return outcome(() => "ab".repeat(-1).length + n);
}

export function padded(n: number): string {
  return outcome(() => "ab".padStart(4294967295).length + n);
}

/** One of the two lengths is an array's, and neither is a constant. */
export function chosen(n: number): string {
  const length = n % 2 === 0 ? -1 : 3;
  return outcome(() => new Array<Value>(length).length) + outcome(() => new Array<number>(length).length);
}

function lessOne(n: number): number {
  const length = (n | 0) - 1;
  return new Array<number>(length).length;
}

/** The same with a length nobody knows, on either side of the least one. */
export function computed(n: number): string {
  return outcome(() => lessOne(n % 4));
}

/** Control: lengths an array can have. */
export function controlLength(n: number): string {
  return outcome(() => new Array<Value>(3).length + new Array<number>(0).length + n);
}
