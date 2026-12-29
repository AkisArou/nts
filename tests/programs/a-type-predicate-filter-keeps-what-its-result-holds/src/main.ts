// `filter` with a type predicate answers an array of the narrower type, whose
// slots differ from the ones it walks: a `string[]` holds references and a
// `(string | number)[]` holds tagged values. Each element kept becomes what the
// result holds. The control walks arrays of one type.

type Mixed = string | number | null | undefined;

function mixed(seed: number): Mixed[] {
  return ["a", seed, null, "b", undefined, seed + 0.5, "c"];
}

export function texts(seed: number): string {
  const found: string[] = mixed(seed).filter((value): value is string => typeof value === "string");
  return `${found.join("|")} ${found.length} ${found.indexOf("b")}`;
}

export function numbers(seed: number): number {
  const found: number[] = mixed(seed).filter((value) => typeof value === "number");
  let sum = found.length * 1000;
  for (const value of found) sum += value;
  return sum;
}

export function present(seed: number): string {
  const found: NonNullable<Mixed>[] = mixed(seed).filter((value): value is NonNullable<Mixed> => value != null);
  return `${found.length} ${found.join("|")}`;
}

export function flags(seed: number): string {
  const values: (boolean | number)[] = [seed > 1, seed, false, 2];
  const found: boolean[] = values.filter((value) => typeof value === "boolean");
  return `${found.length} ${found.join("|")} ${found.includes(true)}`;
}

export function pushedAfter(seed: number): string {
  const found = mixed(seed).filter((value) => typeof value === "string");
  found.push(`d${seed}`);
  found.reverse();
  return found.join("");
}

interface Box {
  readonly size: number;
}

export function boxes(seed: number): number {
  const values: (Box | number)[] = [{ size: seed }, 4, { size: 3 }];
  const found: Box[] = values.filter((value): value is Box => typeof value === "object");
  return found.reduce((sum, box) => sum + box.size, found.length * 100);
}
