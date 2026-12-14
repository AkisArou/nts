// A `DataView` out of bounds throws a `TypeError`, whether or not the result
// of the read is used.
//
// Node (26.13.1), one resizable buffer shrunk under each kind of view:
//
//     fixed    DataView(buffer, 2, 4) over 0, 3 or 5 bytes    TypeError
//     tracking DataView(buffer, 4)    over 0 or 3 bytes       TypeError
//     detached DataView(buffer, 1, 2) after transfer()        TypeError
//
// for `byteLength`, `byteOffset` and every accessor alike, with one message:
// "Cannot perform <operation> on a detached or out-of-bounds ArrayBuffer".
// Where a typed array answers 0 out of bounds, a `DataView` throws.
//
// `nts_dataview_byte_length` used to stop by name on the fixed case, and it was
// `NTS_READS_ONLY` (`pure`), so -O2 deleted a call whose result was unused and
// the stop with it: `view.byteLength;` ran on where `String(view.byteLength)`
// exited 134 (#1475). The test is now `nts_dataview_out_of_bounds`, branched on
// by the lowering, and the helpers after it are total.
//
// `aDataViewAsAnArrayBufferView` reads the same through an `ArrayBufferView`
// parameter, where a `DataView` and a typed array share one representation and
// the read asks which kind it holds.
//
// `aResizeBetweenReads` is the arm a wrong `pure` would break: the same view
// asked three times in one function, with a resize or a transfer between the
// asks. Neither is pure, so neither lets an answer move across it.
//
// The control, `a-data-view-out-of-bounds-throws-control`, is the same shapes
// over views that stay in bounds.

function sized(n: number): number {
  return n > 6 ? 8 : n > 4 ? 5 : n > 2 ? 3 : 0;
}

function described(error: unknown): string {
  return (error as Error).name + ": " + (error as Error).message;
}

function fixedView(n: number): DataView {
  const buffer = new ArrayBuffer(8, { maxByteLength: 16 });
  const view = new DataView(buffer, 2, 4);
  buffer.resize(sized(n));
  return view;
}

function trackingView(n: number): DataView {
  const buffer = new ArrayBuffer(8, { maxByteLength: 16 });
  const view = new DataView(buffer, 4);
  buffer.resize(sized(n));
  return view;
}

function detachedView(n: number): DataView {
  const buffer = new ArrayBuffer(8);
  const view = new DataView(buffer, 1, 2);
  if (n > 2) {
    buffer.transfer();
  }
  return view;
}

// The result unused: the read is a statement and nothing consumes it.
export function byteLengthUnused(n: number): string {
  const view = fixedView(n);
  try {
    view.byteLength;
    return "read";
  } catch (error) {
    return described(error);
  }
}

export function byteLengthUsed(n: number): string {
  const view = fixedView(n);
  try {
    return "read " + view.byteLength;
  } catch (error) {
    return described(error);
  }
}

export function byteOffsetOfAFixedView(n: number): string {
  const view = fixedView(n);
  try {
    return "read " + view.byteOffset;
  } catch (error) {
    return described(error);
  }
}

export function getUint8OfAFixedView(n: number): string {
  const view = fixedView(n);
  try {
    return "read " + view.getUint8(0);
  } catch (error) {
    return described(error);
  }
}

export function setUint8OfAFixedView(n: number): string {
  const view = fixedView(n);
  try {
    view.setUint8(0, 7);
    return "wrote";
  } catch (error) {
    return described(error);
  }
}

// A tracking view starting past the shrunk end is out of bounds too, where at
// 5 bytes it is one byte long: `getUint16` there is a `RangeError` instead.
export function aTrackingView(n: number): string {
  const view = trackingView(n);
  let answer = "";
  try {
    answer += "length " + view.byteLength;
  } catch (error) {
    answer += described(error);
  }
  try {
    answer += "; offset " + view.byteOffset;
  } catch (error) {
    answer += "; " + described(error);
  }
  try {
    answer += "; uint8 " + view.getUint8(0);
  } catch (error) {
    answer += "; " + described(error);
  }
  try {
    answer += "; uint16 " + view.getUint16(0);
  } catch (error) {
    answer += "; " + described(error);
  }
  return answer;
}

export function aDetachedView(n: number): string {
  const view = detachedView(n);
  let answer = "";
  try {
    view.byteLength;
    answer += "length";
  } catch (error) {
    answer += described(error);
  }
  try {
    answer += "; offset " + view.byteOffset;
  } catch (error) {
    answer += "; " + described(error);
  }
  try {
    answer += "; uint8 " + view.getUint8(0);
  } catch (error) {
    answer += "; " + described(error);
  }
  try {
    view.setUint8(0, 7);
    answer += "; wrote";
  } catch (error) {
    answer += "; " + described(error);
  }
  return answer;
}

// `ToIndex` comes first: a negative offset is a `RangeError` even on a view
// that is out of bounds.
export function aNegativeOffsetBeforeTheBounds(n: number): string {
  const view = fixedView(n);
  try {
    return "read " + view.getUint8(n > 4 ? -1 : 0);
  } catch (error) {
    return described(error);
  }
}

// In bounds, out, and in again, in one function: the out-of-bounds test is a
// test and not a latch, and a resize or a transfer between two asks of the
// same view changes the answer.
export function aResizeBetweenReads(n: number): string {
  const buffer = new ArrayBuffer(8, { maxByteLength: 16 });
  const view = new DataView(buffer, 2, 4);
  const before = view.byteLength;
  buffer.resize(sized(n));
  let during = "";
  try {
    during = "" + view.byteLength;
  } catch (error) {
    during = error instanceof TypeError ? "TypeError" : "other";
  }
  buffer.resize(8);
  const after = view.byteLength;
  let moved = "";
  if (n > 0) {
    buffer.transfer();
  }
  try {
    moved = "" + view.byteLength;
  } catch (error) {
    moved = error instanceof TypeError ? "TypeError" : "other";
  }
  return before + " " + during + " " + after + " " + moved;
}

// Through `ArrayBufferView`, which a `DataView` and a typed array both are:
// the read asks which kind it holds, so the `DataView` still throws and the
// typed array (whose `byteLength` out of bounds is 0) still answers.
function lengthOfAView(view: ArrayBufferView): number {
  return view.byteLength;
}

function offsetOfAView(view: ArrayBufferView): number {
  return view.byteOffset;
}

export function aDataViewAsAnArrayBufferView(n: number): string {
  const view = fixedView(n);
  let answer = "";
  try {
    answer += "length " + lengthOfAView(view);
  } catch (error) {
    answer += described(error);
  }
  try {
    answer += "; offset " + offsetOfAView(view);
  } catch (error) {
    answer += "; " + described(error);
  }
  return answer;
}

export function aTypedArrayAsAnArrayBufferView(n: number): string {
  const buffer = new ArrayBuffer(8, { maxByteLength: 16 });
  const view = new Uint8Array(buffer, 2, 4);
  buffer.resize(sized(n));
  try {
    return "length " + lengthOfAView(view);
  } catch (error) {
    return described(error);
  }
}
