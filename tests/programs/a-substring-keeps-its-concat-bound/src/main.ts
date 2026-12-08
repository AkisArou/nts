export function pair(a: number, b: number, index: number): number {
  return (String.fromCharCode(a) + String.fromCharCode(b)).substring(index).length;
}

export function triple(a: number, b: number, c: number, index: number): number {
  return (String.fromCharCode(a) + String.fromCharCode(b) + String.fromCharCode(c))
    .substring(index).length;
}

export function integerPart(value: number, index: number): number {
  return ("<" + String(value | 0) + ">").substring(index).length;
}

export function numberPart(value: number, index: number): number {
  return ("<" + String(value) + ">").substring(index).length;
}

export function booleanPart(value: boolean, index: number): number {
  return ("<" + String(value) + ">").substring(index).length;
}

export function bigintPart(value: bigint, index: number): number {
  return ("<" + String(value) + ">").substring(index).length;
}
