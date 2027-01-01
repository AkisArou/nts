function bigintParts(view: bigint[] | BigInt64Array): string {
  const [first, second] = view;
  return String(first) + " " + String(second);
}

function numberParts(view: number[] | Float64Array): string {
  const [first, second] = view;
  return String(first) + " " + String(second);
}

export function bigintView(seed: number): string {
  const values = [5n, -2n - BigInt(seed & 7)];
  return bigintParts(new BigInt64Array(values)) + " / " + bigintParts(values);
}

export function numberView(seed: number): string {
  const values = [5, -2 - (seed & 7)];
  return numberParts(new Float64Array(values)) + " / " + numberParts(values);
}
