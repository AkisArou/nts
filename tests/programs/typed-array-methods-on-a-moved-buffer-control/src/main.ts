// The same calls, with live buffers and the receiver's full length.

function first(view: Uint16Array): number | undefined {
  return view.at(0);
}

export function transferred(): string {
  const view = new Uint16Array([3, 5]);
  try {
    return String(first(view));
  } catch (error) {
    return (error as Error).message;
  }
}

export function resized(): string {
  const buffer = new ArrayBuffer(8, { maxByteLength: 16 });
  const view = new Uint16Array(buffer, 2, 2);
  view[0] = 3;
  buffer.resize(8);
  try {
    return String(first(view));
  } catch (error) {
    return (error as Error).message;
  }
}

export function resizedInsideComparator(): string {
  const buffer = new ArrayBuffer(8, { maxByteLength: 16 });
  const view = new Uint16Array(buffer);
  view.set([8, 1, 7, 3]);
  view.sort((a, b) => {
    buffer.resize(8);
    return a - b;
  });
  return view.join();
}

export function emptyWindow(): string {
  const buffer = new ArrayBuffer(8, { maxByteLength: 16 });
  const view = new Uint16Array(buffer, 4);
  buffer.resize(8);
  return String(first(view));
}

export function copyTransferred(): string {
  const view = new Uint8Array([1, 2, 3]);
  try {
    return `len ${new Float64Array(view).length}`;
  } catch (error) {
    return `${(error as Error).name}: ${(error as Error).message}`;
  }
}

function copyWindow(view: Uint8Array): Int16Array {
  return new Int16Array(view);
}

export function copyResized(): string {
  const buffer = new ArrayBuffer(8, { maxByteLength: 16 });
  const view = new Uint8Array(buffer, 2, 4);
  view[0] = 9;
  buffer.resize(8);
  try {
    return copyWindow(view).join();
  } catch (error) {
    return `${(error as Error).name}: ${(error as Error).message}`;
  }
}
