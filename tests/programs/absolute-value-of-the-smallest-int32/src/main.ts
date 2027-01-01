// The differential inputs include -2147483648, whose magnitude needs one
// more bit than a signed int32. A negative divisor forces a signed remainder.
export function signedRemainder(n: number): number {
  return Math.abs(n | 0) % -5;
}

export function repeatCount(n: number): string {
  return "a".repeat(Math.abs(n | 0) % 5);
}

export function index(n: number): number {
  return [10, 11, 12, 13, 14][Math.abs(n | 0) % 5];
}

export function mask(n: number): number {
  return Math.abs(n | 0) & 7;
}

export function shift(n: number): number {
  return Math.abs(n | 0) >> 3;
}

// The shift excludes the smallest int32, so the magnitude still fits int32.
export function narrowedControl(n: number): string {
  return "a".repeat(Math.abs((n | 0) >> 1) % 5);
}

export function negate(n: number): number {
  const magnitude = n >>> 0;
  if (magnitude < 1 || magnitude > 2147483648) return 7;
  return -magnitude;
}

export function divide(n: number): number {
  return ((n | 0) / -1) % 5;
}
