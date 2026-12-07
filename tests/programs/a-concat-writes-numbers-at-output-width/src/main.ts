const INTEGERS = [
  0, -0, -1, 1, 9, 10, 99, 100, 999, 1000, 9999, 10000, 99999, 100000,
  999999, 1000000, 9999999, 10000000, 99999999, 100000000, 999999999,
  1000000000, 2147483647, -2147483648,
];
const DOUBLES = [4294967296, -4294967296, 1.25, 1e21, 1e-7, 5e-324, NaN, Infinity, -Infinity];

export function integers(seed: number): string {
  let out = "";
  for (let i = 0; i < INTEGERS.length; i++) {
    const n = INTEGERS[(i + (seed & 3)) % INTEGERS.length]! | 0;
    out += `a${n}z`;
    out += `Ω${n}ζ`;
  }
  return out;
}

export function doubles(seed: number): string {
  let out = "";
  for (let i = 0; i < DOUBLES.length; i++) {
    const n = DOUBLES[(i + (seed & 3)) % DOUBLES.length]!;
    out += `a${n}z`;
    out += `Ω${n}ζ`;
  }
  return out;
}
