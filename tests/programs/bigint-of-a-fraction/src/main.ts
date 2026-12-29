// `BigInt` of a number that is no integer throws a RangeError naming it.
//
// The control converts integers.

export function control(n: number): string {
  const whole = n | 0;
  return `${BigInt(whole)} ${BigInt(-whole)} ${BigInt(whole * 2 ** 60)}`;
}

function converted(n: number): string {
  try {
    return `${BigInt(n)}`;
  } catch (error) {
    return error instanceof RangeError ? `${error.name}: ${error.message}` : "another error";
  }
}

/** Inputs stay under a thousand: a bigint holds 128 bits. */
export function refused(given: number): string {
  const n = given % 1000;
  return `${converted(n + 0.5)}, ${converted(n / 0)}, ${converted(-n / 0)}, ${converted(n * NaN)}`;
}

export function small(given: number): string {
  const n = given % 1000;
  return `${converted(n / 1024)}, ${converted(-0)}, ${converted(n * 1e30)}`;
}

console.log(control(3));
console.log(refused(1));
console.log(small(5));
console.log(small(1024));
