// The control for `a-data-view-out-of-bounds-throws`: the same shapes, with
// every view in bounds. The one difference is the buffer's size after the
// resize -- 6, 8, 12 or 16 bytes, each of which holds the fixed view at 2..6
// and the tracking one from 4 -- and, for the detached arm, the absent
// `transfer()`.

function sized(n: number): number {
  return n > 6 ? 16 : n > 4 ? 12 : n > 2 ? 8 : 6;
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

function attachedView(n: number): DataView {
  const buffer = new ArrayBuffer(8);
  const view = new DataView(buffer, 1, 2);
  view.setUint8(0, n > 2 ? 9 : 4);
  return view;
}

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
    return "wrote " + view.getUint8(0);
  } catch (error) {
    return described(error);
  }
}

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

export function anAttachedView(n: number): string {
  const view = attachedView(n);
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

export function aNegativeOffsetBeforeTheBounds(n: number): string {
  const view = fixedView(n);
  try {
    return "read " + view.getUint8(n > 4 ? -1 : 0);
  } catch (error) {
    return described(error);
  }
}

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
  return before + " " + during + " " + after;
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
