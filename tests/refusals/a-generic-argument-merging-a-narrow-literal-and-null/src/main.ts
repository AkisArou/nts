// expect: so `size` has no storage at any offset and a pointer cast cannot widen a struct
//
// The ReadableStream byte-source constructor in
// runtime/web-platform/src/streams/readable.ts passes this choice to a generic
// reader. The literal writes only highWaterMark. That field is narrowed in
// the literal arm to a number, while a QueuingStrategy holds an optional
// number. The control builds the destination layout before passing it on.
interface QueuingStrategy<T> {
  highWaterMark?: number;
  size?: (chunk: T) => number;
}

function read<T>(strategy: QueuingStrategy<T> | null, defaultMark: number): number {
  if (strategy === null) return defaultMark;
  return strategy.highWaterMark ?? defaultMark;
}

export function byteWaterMark(highWaterMark: number | undefined): number {
  return read(highWaterMark === undefined ? null : { highWaterMark }, 0);
}

export function byteWaterMarkContextual(highWaterMark: number | undefined): number {
  const strategy: QueuingStrategy<unknown> = { highWaterMark };
  return read(highWaterMark === undefined ? null : strategy, 0);
}
