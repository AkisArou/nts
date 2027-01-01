function parts(view: any): string {
  const [first, second] = view;
  return typeof first + " " + String(first) + " " + String(second);
}

function erasedText(view: unknown): string {
  return String(view);
}

class Derived extends BigInt64Array {}
class NumericDerived extends Float64Array {}

export function signedView(seed: number): string {
  return parts(new BigInt64Array([5n, -2n - BigInt(seed & 7)]));
}

export function unsignedView(seed: number): string {
  return parts(new BigUint64Array([5n, -2n - BigInt(seed & 7)]));
}

export function numberView(seed: number): string {
  return parts(new Float64Array([5, -2 - (seed & 7)]));
}

export function bigintText(seed: number): string {
  const derived = new Derived(3);
  derived[0] = -2n;
  return erasedText(new BigUint64Array([-1n, BigInt(seed & 7)])) + " / " + String(derived) + " / " + parts(derived);
}

export function numberText(seed: number): string {
  const derived = new NumericDerived(3);
  derived[0] = -2;
  return erasedText(new Float64Array([-1, seed & 7])) + " / " + String(derived) + " / " + parts(derived);
}
