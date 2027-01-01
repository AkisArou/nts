// run: check
// An empty string array must stop when a second name asks for object slots.
interface Point { n: number }

function read(value: unknown): string {
  const points = value as Point[];
  const words = value as string[];
  words.push("str");
  points.push({ n: 3 });
  return String(points[0]!.n) + points.length;
}

export function throughUnknown(): string {
  const empty: string[] = [];
  return read(empty);
}
