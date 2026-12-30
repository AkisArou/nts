// expect: `Number`, a name from an enclosing scope
declare global {
  interface Number {
    readonly isVector2?: undefined;
  }
}

type NumberType = typeof Number;

export function direct(value: number): number {
  return Math.log2(Number(value));
}

export function control(value: number): string {
  return value.toPrecision(2);
}
