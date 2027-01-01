interface Point {
  x: number;
  y: number;
}

export function parsePoints(n: number): string {
  const text = '{"x":1,"y":' + (Number.isFinite(n) ? n | 0 : 0) + '}';
  const concise: (input: string) => Point = input => JSON.parse(input);
  const block: (input: string) => Point = input => { return JSON.parse(input); };
  const written = (input: string): Point => JSON.parse(input);
  const mapped: Point[] = [text].map(input => JSON.parse(input));
  const mappedWritten: Point[] = [text].map((input): Point => JSON.parse(input));
  return [concise(text).y, block(text).y, written(text).y, mapped[0].y, mappedWritten[0].y].join(",");
}
