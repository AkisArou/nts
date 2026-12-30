// expect: an `Object` static over something that is not an object here
//
// convertHeadersInit in runtime/web-platform/src/fetch/headers.ts enumerates
// the actual own properties after viewing its input as a Record. Removing the
// assertion still refuses the erased union. The concrete receiver is a control.
type Init = { accept: string } | { content: string };

export function pairs(init: Init): string {
  const record = init as Readonly<Record<string, unknown>>;
  return Object.entries(record)[0]![0];
}

export function pairsConcrete(init: { accept: string }): string {
  return Object.entries(init)[0]![0];
}
