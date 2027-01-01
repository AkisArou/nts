class Bytes extends Uint8Array {}
class Pixel extends Bytes {}

function makeView(n: number): Uint8Array {
  return n > 0 ? new Pixel([n & 255, 7]) : new Bytes([n & 255, 7]);
}

export function viewSubclass(n: number): number {
  console.log(makeView(n));
  console.log(new Bytes(0));
  return n;
}

export function viewSubclassControl(n: number): number {
  console.log((n > 0 ? "Pixel" : "Bytes") + "(2) [Uint8Array] [ " + String(n & 255) + ", 7 ]");
  console.log("Bytes(0) [Uint8Array] []");
  return n;
}
