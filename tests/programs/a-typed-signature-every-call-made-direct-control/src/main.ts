// The control of `a-typed-signature-every-call-made-direct`: two closures
// arrive, and the call stays a call through the signature.
function drive(f: (x: number) => number, times: number): number {
  let total = 0;
  for (let i = 0; i < times; i++) total = (total ^ f(i)) | 0;
  return total;
}

const seed = 7;
console.log(drive((x: number): number => (x * 3 + seed) | 0, 8));
console.log(drive((x: number): number => (x * 5 - seed) | 0, 8));
