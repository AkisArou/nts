// The write must run even though this initializer produces only null, and the
// exported function reads it once the module has finished evaluating.
//
// Control: `untouched`, which no `await` writes.
let changed = 0;
export const y = await (changed = 1, null);

export function read(n: number): number {
  return changed + n;
}

let still = 2;
export function untouched(n: number): number {
  return still + n;
}
