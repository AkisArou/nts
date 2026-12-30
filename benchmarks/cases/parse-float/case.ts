function text(index: number): string {
  switch (index & 7) {
    case 0: return "1234.125tail";
    case 1: return " \t+7654.25tail";
    case 2: return "-3141.5tail";
    case 3: return "  2718.75tail";
    case 4: return "+1618.25tail";
    case 5: return " \n-1414.125tail";
    case 6: return ".625tail";
    default: return "  -6931.875tail";
  }
}

export function work(seed: number): number {
  let total = 0;
  const count = 128 + ((seed | 0) & 15);
  for (let index = 0; index < count; index++) {
    total += parseFloat(text(index + seed));
  }
  return total;
}

export const seed = 3;
