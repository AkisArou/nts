class Text { held = ""; }
function swap(text: Text, n: number, again: number): number {
  // The recursion keeps this a call.
  if (again > 0) return swap(text, n, again - 1);
  const first = "one piece of text, long enough to be stored " + n;
  text.held = first;
  const read = text.held;
  const length = read.length;
  const other = "two bits of text, that take the same memory " + n;
  const seen = first.charCodeAt(0) + first.length;
  text.held = other;
  return length + seen;
}
export function work(n: number): number {
  return swap(new Text(), n, 1);
}
