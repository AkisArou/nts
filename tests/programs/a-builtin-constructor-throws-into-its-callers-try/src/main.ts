// Each constructor throws in a function of its own, called from a `try`. Each
// control gives the same function an argument the constructor takes.

function caught(run: (by: number) => number, by: number): string {
  try {
    return "made " + run(by);
  } catch (error) {
    return error instanceof RangeError ? "RangeError" : "another error";
  }
}

function anArray(by: number): number {
  return new Array<number>(by).length;
}

export function ofAnArray(n: number): string {
  return caught(anArray, -1 - (n & 7));
}

export function ofAnArrayControl(n: number): string {
  return caught(anArray, n & 7);
}

function bytes(by: number): number {
  return new Uint8Array(by).length;
}

export function ofBytes(n: number): string {
  return caught(bytes, -1 - (n & 7));
}

export function ofBytesControl(n: number): string {
  return caught(bytes, n & 7);
}

function signed(by: number): number {
  return new Int8Array(by).length;
}

export function ofSigned(n: number): string {
  return caught(signed, -1 - (n & 7));
}

export function ofSignedControl(n: number): string {
  return caught(signed, n & 7);
}

function shorts(by: number): number {
  return new Int16Array(by).length;
}

export function ofShorts(n: number): string {
  return caught(shorts, -1 - (n & 7));
}

export function ofShortsControl(n: number): string {
  return caught(shorts, n & 7);
}

function words(by: number): number {
  return new Int32Array(by).length;
}

export function ofWords(n: number): string {
  return caught(words, -1 - (n & 7));
}

export function ofWordsControl(n: number): string {
  return caught(words, n & 7);
}

function singles(by: number): number {
  return new Float32Array(by).length;
}

export function ofSingles(n: number): string {
  return caught(singles, -1 - (n & 7));
}

export function ofSinglesControl(n: number): string {
  return caught(singles, n & 7);
}

function doubles(by: number): number {
  return new Float64Array(by).length;
}

export function ofDoubles(n: number): string {
  return caught(doubles, -1 - (n & 7));
}

export function ofDoublesControl(n: number): string {
  return caught(doubles, n & 7);
}

function atAnOffset(by: number): number {
  return new Uint8Array(new ArrayBuffer(8), by).length;
}

export function ofAnOffset(n: number): string {
  return caught(atAnOffset, 9 + (n & 7));
}

export function ofAnOffsetControl(n: number): string {
  return caught(atAnOffset, n & 7);
}

function atAnAlignment(by: number): number {
  return new Uint16Array(new ArrayBuffer(16), by).length;
}

export function ofAnAlignment(n: number): string {
  return caught(atAnAlignment, 1 + 2 * (n & 3));
}

export function ofAnAlignmentControl(n: number): string {
  return caught(atAnAlignment, 2 * (n & 3));
}

function aWindow(by: number): number {
  return new Uint8Array(new ArrayBuffer(8), 0, by).length;
}

export function ofAWindow(n: number): string {
  return caught(aWindow, 9 + (n & 7));
}

export function ofAWindowControl(n: number): string {
  return caught(aWindow, n & 7);
}

function aBuffer(by: number): number {
  return new ArrayBuffer(by).byteLength;
}

export function ofABuffer(n: number): string {
  return caught(aBuffer, -1 - (n & 7));
}

export function ofABufferControl(n: number): string {
  return caught(aBuffer, n & 7);
}

function aGrowingBuffer(by: number): number {
  return new ArrayBuffer(by, { maxByteLength: 8 }).byteLength;
}

export function ofAGrowingBuffer(n: number): string {
  return caught(aGrowingBuffer, 9 + (n & 7));
}

export function ofAGrowingBufferControl(n: number): string {
  return caught(aGrowingBuffer, n & 7);
}

function aView(by: number): number {
  return new DataView(new ArrayBuffer(8), by).byteLength;
}

export function ofAView(n: number): string {
  return caught(aView, 9 + (n & 7));
}

export function ofAViewControl(n: number): string {
  return caught(aView, n & 7);
}

// A second call between the constructor and the `try`, and a value of its own
// that the throw lets go.
function deeper(by: number): number {
  const text = "bytes " + by;
  return text.length + bytes(by);
}

export function throughTwoCalls(n: number): string {
  return caught(deeper, -1 - (n & 7));
}

export function throughTwoCallsControl(n: number): string {
  return caught(deeper, n & 7);
}

class Bytes extends Uint8Array {}

function aSubclass(by: number): number {
  return new Bytes(by).length;
}

export function ofASubclass(n: number): string {
  return caught(aSubclass, -1 - (n & 7));
}

export function ofASubclassControl(n: number): string {
  return caught(aSubclass, n & 7);
}
