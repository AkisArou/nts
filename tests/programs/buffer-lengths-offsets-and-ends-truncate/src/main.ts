// A length, an offset or an end with a fraction names the whole number below it
// (`ToIndex`, `ToIntegerOrInfinity`), in every place one makes storage or a
// window onto it. `new Array` is the one that refuses: a length is exact there.

function half(n: number): number {
  return n > 0 ? 2.5 : 3.5;
}

function counted(): Uint8Array {
  const bytes = new Uint8Array(8);
  for (let i = 0; i < 8; i++) {
    bytes[i] = i + 1;
  }
  return bytes;
}

export function windows(n: number): string {
  const buffer = new ArrayBuffer(32);
  const written = new Float64Array(buffer, 8.7, 1.5);
  const computed = new Int16Array(buffer, 2.5, half(n));
  return `${written.length} ${written.byteOffset} ${computed.length} ${computed.byteLength}`;
}

export function buffers(n: number): string {
  const written = new ArrayBuffer(3.5);
  const computed = new ArrayBuffer(half(n));
  const over = new Uint8Array(computed);
  const cut = computed.slice(half(n) - 2, half(n));
  return `${written.byteLength} ${computed.byteLength} ${over.length} ${cut.byteLength}`;
}

export function subarrays(n: number): string {
  const bytes = counted();
  const written = bytes.subarray(0.5, 2.7);
  const fromEnd = bytes.subarray(-2.5);
  const computed = bytes.subarray(half(n), half(n) + 2.2);
  return `${written.length} ${written.join()} ${fromEnd.length} ${fromEnd.join()} ${computed.length} ${computed.join()}`;
}

export function slices(n: number): string {
  const bytes = counted();
  const written = bytes.slice(0.5, 2.7);
  const computed = bytes.slice(half(n), half(n) + 2.2);
  const list = [1, 2, 3, 4, 5, 6, 7, 8].slice(half(n), half(n) + 2.2);
  return `${written.length} ${written.join()} ${computed.length} ${computed.join()} ${list.length} ${list.join()}`;
}

export function dataViews(n: number): string {
  const view = new DataView(new ArrayBuffer(8), 1.5, half(n));
  view.setUint8(1.9, 7);
  return `${view.byteLength} ${view.byteOffset} ${view.getUint8(1)} ${view.getUint8(half(n) - 2)}`;
}

export function arrays(n: number): string {
  try {
    const list = new Array<number>(half(n));
    return `made ${list.length}`;
  } catch (error) {
    return error instanceof RangeError ? error.message : "another error";
  }
}
