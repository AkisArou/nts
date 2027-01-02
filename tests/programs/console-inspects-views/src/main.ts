export function typed(): number {
  console.log(new Uint8Array([0, 15, 255]));
  return 0;
}

export function typedControl(): number {
  console.log("Uint8Array(3) [ 0, 15, 255 ]");
  return 0;
}

export function bigintViews(): number {
  console.log(new BigInt64Array(1));
  console.log(new BigUint64Array(1));
  return 0;
}

export function bigintViewsControl(): number {
  console.log("BigInt64Array(1) [ 0n ]");
  console.log("BigUint64Array(1) [ 0n ]");
  return 0;
}

export function buffer(): number {
  console.log(new Uint8Array([0, 15, 255]).buffer);
  return 0;
}

export function bufferControl(): number {
  console.log("ArrayBuffer { [Uint8Contents]: <00 0f ff>, [byteLength]: 3 }");
  return 0;
}

export function hidden(): number {
  const view = new Uint16Array(new ArrayBuffer(16), 4, 2);
  view[0] = 15;
  console.log("%o", view);
  return 0;
}

export function hiddenControl(): number {
  console.log([
    "Uint16Array(2) [",
    "  15,",
    "  0,",
    "  [BYTES_PER_ELEMENT]: 2,",
    "  [length]: 2,",
    "  [byteLength]: 4,",
    "  [byteOffset]: 4,",
    "  [buffer]: ArrayBuffer { [byteLength]: 16 }",
    "]",
  ].join("\n"));
  return 0;
}
