export function direct(value: number): string {
  return value.toPrecision(2) + ":" + value.toExponential(1);
}
