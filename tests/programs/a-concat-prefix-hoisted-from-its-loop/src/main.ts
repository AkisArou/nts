// A loop's concatenation reads a prefix made outside the loop. Its header is
// loaded once before the loop where that is sound, and each control below must
// still agree with node:
// - `grown`: the prefix is the left operand of a `+=` chain inside the loop,
//   so an append that could grow it in place consumes it;
// - `inner`: the prefix is made inside the loop, so it takes no view;
// - `parameter` and `field`: a prefix the function receives or reads, outside
//   the loop, which takes a view.
// expect-ir: c llvm: concat parts in loops of fromParameter are viewed
// expect-ir: c llvm: concat parts in loops of fromField are viewed
class Box {
  readonly label: string;
  constructor(label: string) {
    this.label = label;
  }
}

export function grown(seed: number): string {
  let prefix = "p" + String(seed | 0);
  let out = "";
  for (let i = 0; i < 6; i++) {
    const s = prefix + String(i);
    prefix += "+" + i;
    out += s + "|" + prefix + ",";
  }
  return out;
}

export function inner(seed: number): string {
  let out = "";
  for (let i = 0; i < 6; i++) {
    const prefix = "q" + String((seed | 0) + i);
    out += prefix + String(i) + ",";
  }
  return out;
}

function fromParameter(prefix: string, count: number): string {
  let out = "";
  for (let i = 0; i < count; i++) {
    out += prefix + String(i) + ";";
  }
  return out;
}

export function parameter(seed: number): string {
  return fromParameter("Ω" + String(seed | 0), 5) + fromParameter("r", 3);
}

function fromField(box: Box, count: number): string {
  const label = box.label;
  let out = "";
  for (let i = 0; i < count; i++) {
    out += label + String(i) + ";";
  }
  return out;
}

export function field(seed: number): string {
  return fromField(new Box("f" + String(seed | 0)), 4) + fromField(new Box("ζ"), 2);
}
