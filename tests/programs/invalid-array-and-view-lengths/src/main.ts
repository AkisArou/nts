// Odd fixed buffers reject a tracking Uint16Array. An explicit one-element
// window fits the same buffer, and a resizable buffer can track whole elements.
function makeView(bytes: number): number {
  return new Uint16Array(new ArrayBuffer(bytes)).length;
}

function viewOneCallDeeper(bytes: number): number {
  return makeView(bytes) + 1;
}

export function bufferLength(n: number): string {
  const bytes = 4 - (n & 1);
  try {
    return "length " + viewOneCallDeeper(bytes);
  } catch (error) {
    return (error as Error).name + ": " + (error as Error).message;
  }
}

export function fixedWindow(n: number): number {
  return new Uint16Array(new ArrayBuffer(4 - (n & 1)), 0, 1).length;
}

export function trackingResizable(n: number): number {
  const buffer = new ArrayBuffer(4 - (n & 1), { maxByteLength: 8 });
  return new Uint16Array(buffer).length;
}

function writeLength(array: number[], length: number): void {
  array.length = length;
}

export function arrayLength(n: number): string {
  const array = [1, 2];
  try {
    writeLength(array, -(n & 1));
    return "length " + array.length;
  } catch (error) {
    return (error as Error).name + ": " + (error as Error).message + "; length " + array.length;
  }
}

export function fractionalLength(n: number): string {
  const array = [1, 2];
  try {
    array.length = 1 - (n & 1) / 2;
    return "length " + array.length;
  } catch (error) {
    return (error as Error).name + ": " + (error as Error).message + "; length " + array.length;
  }
}

export function writtenUndefined(n: number): string {
  const bytes = 4 - (n & 1);
  try {
    return "length " + new Uint16Array(new ArrayBuffer(bytes), 0, undefined).length;
  } catch (error) {
    return (error as Error).name + ": " + (error as Error).message;
  }
}

function windowWithLength(buffer: ArrayBuffer, length: number | undefined): number {
  return new Uint16Array(buffer, 0, length).length;
}

export function optionalLength(n: number): string {
  const bytes = 4 - (n & 1);
  const length = (n & 2) === 0 ? undefined : 1;
  try {
    return "length " + windowWithLength(new ArrayBuffer(bytes), length);
  } catch (error) {
    return (error as Error).name + ": " + (error as Error).message;
  }
}

export function voidLength(n: number): string {
  const bytes = 4 - (n & 1);
  let evaluated = false;
  try {
    const view = new Uint16Array(new ArrayBuffer(bytes), 0, void (evaluated = true));
    return "length " + view.length + "; evaluated " + evaluated;
  } catch (error) {
    return (error as Error).name + ": " + (error as Error).message + "; evaluated " + evaluated;
  }
}

function rewrap(view: Uint16Array): number {
  return new Uint16Array(view.buffer).length;
}

export function inheritedBuffer(n: number): string {
  const bytes = 4 - (n & 1);
  try {
    return "length " + rewrap(new Uint16Array(new ArrayBuffer(bytes), 0, 1));
  } catch (error) {
    return (error as Error).name + ": " + (error as Error).message;
  }
}
