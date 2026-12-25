// An int32 formatted into a concatenation is written with the sign and digit
// count its range proves. Each loop bounds its counter differently: below
// zero, across a digit boundary, and a control whose int32 comes from a
// parameter with no range at all (its digits are counted at run time).
// expect-ir: c llvm: count str.fragment.int32 in negative >= 1
// expect-ir: c llvm: count str.fragment.int32 in crossing >= 1
// expect-ir: c llvm: count str.fragment.int32 in either >= 1
// expect-ir: c llvm: count str.fragment.int32 in unproved >= 1
export function negative(seed: number): string {
  let out = "";
  for (let i = -15; i < 0; i++) {
    out += "n" + String(i) + ",";
  }
  return out + (seed | 0);
}

export function crossing(seed: number): string {
  let out = "";
  for (let i = 8; i <= 12; i++) {
    out += "c" + String(i) + ",";
  }
  return out + (seed | 0);
}

export function either(seed: number): string {
  let out = "";
  for (let i = -3; i <= 3; i++) {
    out += "e" + String(i * 4) + ",";
  }
  return out + (seed | 0);
}

export function unproved(value: number): string {
  const n = value | 0;
  return "u" + String(n) + "," + String(-2147483648 + (n & 1)) + "," + String(2147483647 - (n & 1));
}
