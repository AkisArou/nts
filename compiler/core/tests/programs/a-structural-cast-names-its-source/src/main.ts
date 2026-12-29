// The stop a structural cast ends in quotes the cast as the source spells it,
// and says where. The dash above it is a character of three bytes: — .
export function contains(value: unknown): boolean {
  const held = value as { side: number };
  return "side" in held;
}

export function work(n: number): boolean {
  const value: unknown = n === 27 ? n : { side: n };
  return contains(value);
}
