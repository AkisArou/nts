// expect: emit-c --napi -> calls typeof exports.genericBacking === "undefined"
// control: exports.plainBacking(17) === 21
//
// Reproduces: a `Uint8Array` subclass generic in its buffer type
// (`Bytes<T extends ArrayBufferLike> extends Uint8Array<T>`) is refused at its
// base -- "a base `Uint8Array` of unrepresentable type" -- so `genericBacking`
// is not published.
//
// The control differs in one thing: its subclass fixes the buffer type,
// `extends Uint8Array<ArrayBuffer>`, and is published (21 on input 17).
//
// This replaced a-generic-alias-result-on-a-typed-array-subclass, which named
// the Node26 Buffer split's backing view through a generic alias. Its subject
// and its control both stopped at this base, so the addon had nothing to link
// and it measured nothing (DID NOT LINK) on every main pin since 2026-11-26.
// The alias result is measured again once this base compiles. The lost
// local/slowbuffer-length-static.js pass stays attributed here.

class Bytes<T extends ArrayBufferLike = ArrayBufferLike> extends Uint8Array<T> {
  constructor(buffer: T) { super(buffer); }
}

class PlainBytes extends Uint8Array<ArrayBuffer> {
  constructor(buffer: ArrayBuffer) { super(buffer); }
}

export function genericBacking(value: number): number {
  const bytes = new Bytes(new ArrayBuffer(4));
  bytes[1] = value;
  return bytes[1]! + bytes.length;
}

export function plainBacking(value: number): number {
  const bytes = new PlainBytes(new ArrayBuffer(4));
  bytes[1] = value;
  return bytes[1]! + bytes.length;
}
