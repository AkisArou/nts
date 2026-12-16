// A typed signature whose every call a later pass makes direct: no call goes
// through it any more, and the signature lowering chose to type stays typed,
// so its declaration stays. The control gives the call two closures, and it
// stays a call through the signature.
function drive(f: (x: number) => number, times: number): number {
  let total = 0;
  for (let i = 0; i < times; i++) total = (total ^ f(i)) | 0;
  return total;
}

const seed = 7;
console.log(drive((x: number): number => (x * 3 + seed) | 0, 8));
