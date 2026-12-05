// Keep tiny interior slices while their independently built owners go out
// of scope. Each owner is large enough that keeping it for one slice would
// dominate the storage of the surviving array.
export function work(seed: number): number {
  const slices: string[] = [];
  for (let i = 0; i < 24; i++) {
    let owner = String.fromCharCode(65 + ((seed + i) & 15)) + "bcdefghijklmnop";
    for (let power = 0; power < 13; power++) owner += owner;
    const start = ((seed + i) & 127) * 16;
    slices.push(owner.slice(start, start + 24));
  }
  let checksum = 0;
  for (let i = 0; i < slices.length; i++) {
    const slice = slices[i]!;
    checksum += slice.length * slice.charCodeAt(0) + slice.charCodeAt(16);
  }
  return checksum;
}

export const seed = 3;
