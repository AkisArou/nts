// expect: whose representation is unknown
class Holder {
  constructor(public parts: string[]) {}
}

export function work(n: number): number {
  const parts: string[] = ["a", "b"];
  const [wide]: [Object[]] = [parts];
  wide.push(new Holder(parts));
  return parts.length + n;
}

export function control(n: number): number {
  const parts: string[] = ["a", "b"];
  const [alias]: [string[]] = [parts];
  alias.push("c");
  return parts.length + n;
}
