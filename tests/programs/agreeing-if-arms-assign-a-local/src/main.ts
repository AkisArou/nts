// Both predecessors carry the same parameter, which replaces the old local.
export function initializedString(c: boolean, y: string): string {
  let x = "init";
  if (c) x = y;
  else x = y;
  return x;
}

export function uninitializedString(c: boolean, y: string): string {
  let x: string;
  if (c) {
    x = y;
  } else {
    x = y;
  }
  return x;
}

export function initializedNumber(c: boolean, y: number): number {
  let x = 1729;
  if (c) {
    x = y;
  } else {
    x = y;
  }
  return x;
}

export function uninitializedNumber(c: boolean, y: number): number {
  let x: number;
  if (c) x = y;
  else x = y;
  return x;
}

// The expression result differs while the assignment agrees.
export function conditional(c: boolean, y: number): number {
  let x = 1729;
  const branch = c ? (x = y, 1) : (x = y, 2);
  return x + branch;
}

// Changing only the else assignment makes the binding edge-dependent.
export function disagreeingString(c: boolean, y: string): string {
  let x = "init";
  if (c) x = y;
  else x = "else";
  return x;
}

export function disagreeingNumber(c: boolean, y: number): number {
  let x: number;
  if (c) x = y;
  else x = 1729;
  return x;
}
