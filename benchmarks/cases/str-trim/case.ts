function text(index: number): string {
  switch (index & 7) {
    case 0: return "oak";
    case 1: return " \tbeech ";
    case 2: return "maple";
    case 3: return "  fir";
    case 4: return "willow";
    case 5: return "pine\n";
    case 6: return "cedar";
    default: return "  elm\t ";
  }
}

export function work(seed: number): number {
  let total = 0;
  const count = 128 + ((seed | 0) & 15);
  for (let index = 0; index < count; index++) {
    const trimmed = text(index + seed).trim();
    total += trimmed.length * trimmed.charCodeAt(0);
  }
  return total;
}

export const seed = 3;
