// expect: an array of `string` where an array of `Object` is wanted, whose representation is unknown
class Holder {
  constructor(public parts: string[]) {}
}

export function work(n: number): number {
  const parts: string[] = ["a", "b"];
  (parts as Object[]).push(new Holder(parts));
  return parts.length + n;
}

export function control(n: number): number {
  const parts: string[] = ["a", "b"];
  // `satisfies` keeps the source type, so the alias can only push strings.
  (parts satisfies Object[]).push("c");
  return parts.length + n;
}
