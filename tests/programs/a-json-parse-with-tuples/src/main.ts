interface Point { x: number }
interface Wire {
  mixed: [number, string];
  references: readonly [Point, string];
  pair: [number, number];
  empty: [];
}

export function tuples(n: number): string {
  const first = Number.isFinite(n) ? n : 0;
  const text = "[" + first + ",2]";
  const control: number[] = JSON.parse(text);
  const wire: Wire = JSON.parse('{"mixed":[3,"a"],"references":[{"x":4},"b"],"pair":' + text + ',"empty":[]}');
  return wire.mixed[1] + wire.mixed[0] + wire.references[0].x + wire.references[1]
    + (wire.pair[0] + wire.pair[1]) + "/" + control[0] + control[1] + "/" + wire.empty.length;
}
