// The return layout that each caller names must be the one its copy returns.
// In a shared body, joining T introduced a third layout for the nested value.

function recordForRead<T>(value: T): { o: { v: T }; n: number } {
  return { o: { v: value }, n: 1 };
}

export function readOuterField(n: number): number {
  const first = recordForRead<number | undefined>(n);
  const second = recordForRead<number | null>(n + 1);
  if (second === null) return -1;
  return first.n;
}

function recordForJson<T>(value: T): { o: { v: T }; n: number } {
  return { o: { v: value }, n: 1 };
}

export function readAndWriteNestedRecord(n: number): string {
  const first = recordForJson<number | undefined>(n);
  const second = recordForJson<number | null>(n + 1);
  const keep: unknown = second;
  if (keep === null) return "-";
  return first.n + ":" + first.o.v + ":" + JSON.stringify(first);
}

function tupleRecord<T>(value: T): { pair: [string, T]; n: number } {
  return { pair: ["key", value], n: 1 };
}

export function writeNestedTuple(n: number): string {
  const first = tupleRecord<number | undefined>(n);
  const second = tupleRecord<number | null>(n + 1);
  return first.n + ":" + JSON.stringify(second);
}

function literalRecord<T>(value: T): { o: { v: T }; n: number } {
  return { o: { v: value }, n: 1 };
}

export function sameAbsenceDifferentTypes(n: number): string {
  const first = literalRecord<4 | undefined>(n > 0 ? 4 : undefined);
  const second = literalRecord<5 | undefined>(n > 0 ? 5 : undefined);
  return JSON.stringify(first) + ":" + JSON.stringify(second);
}

function controlRecord<T>(value: T): { o: { v: T }; n: number } {
  return { o: { v: value }, n: 1 };
}

export function singleCopy(n: number): string {
  const result = controlRecord<number | undefined>(n);
  return result.n + ":" + result.o.v + ":" + JSON.stringify(result);
}

// The signature's inferred result can be shallow in the snapshot even
// though the return expression and each call have specific layouts.
function inferredRecord<T>(value: T) {
  const o = { v: value, w: [value] };
  return { o, n: 1 };
}

export function readInferredFields(n: number): string {
  const first = inferredRecord<number | undefined>(n);
  const second = inferredRecord<number | null>(n);
  if (second === null) return "-";
  return first.n + ":" + first.o.v;
}

export function writeInferredRecord(n: number): string {
  const first = inferredRecord<number | undefined>(n);
  const keep: unknown = inferredRecord<number | null>(n + 1);
  if (keep === null) return "-";
  return first.n + ":" + first.o.v + ":" + JSON.stringify(first);
}

function inferredControl<T>(value: T) {
  const o = { v: value, w: [value] };
  return { o, n: 1 };
}

export function singleInferredCopy(n: number): string {
  const result = inferredControl<number | undefined>(n);
  return result.n + ":" + result.o.v + ":" + JSON.stringify(result);
}
