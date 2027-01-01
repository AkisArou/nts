type Figure =
  | { kind: "circle" | 1; radius: number }
  | { kind: "rectangle"; width: number };

function figure(n: number): Figure {
  if (n < 0) return { kind: "circle", radius: n * n };
  if (n === 0) return { kind: "rectangle", width: 7 };
  return { kind: 1, radius: n + 3 };
}

function describe(kind: string | number): string {
  return typeof kind + ":" + String(kind);
}

export function readKind(n: number): string {
  return describe(figure(n).kind);
}

export function readIndexedKind(n: number): string {
  return describe(figure(n)["kind"]);
}

export function narrowKind(n: number): number {
  const shape = figure(n);
  return shape.kind === "rectangle" ? shape.width : shape.radius;
}

export function narrowKindValue(n: number): number {
  const shape = figure(n);
  return typeof shape.kind === "string" ? shape.kind.length : shape.kind + 100;
}

export function switchKind(n: number): number {
  const shape = figure(n);
  switch (shape.kind) {
    case "rectangle": return shape.width;
    case "circle": return shape.radius + 10;
    case 1: return shape.radius + 20;
  }
}

// Both arms put a string in their leading slot.
type Uniform =
  | { kind: "circle" | "disk"; radius: number }
  | { kind: "rectangle"; width: number };

export function uniformKind(n: number): number {
  const shape: Uniform = n < 0
    ? { kind: "circle", radius: n * n }
    : n === 0
      ? { kind: "rectangle", width: 7 }
      : { kind: "disk", radius: n + 3 };
  switch (shape.kind) {
    case "rectangle": return shape.width;
    case "circle": return shape.radius + 10;
    case "disk": return shape.radius + 20;
  }
}
