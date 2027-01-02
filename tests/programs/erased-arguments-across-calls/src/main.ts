// Eight erased inputs exercise both register and stack arguments. A number
// and a typed reference follow them. Each erased input contributes to the
// answer so a bad tag, payload or argument position is observable.
class Box {
  constructor(public value: number) {}
}

function part(value: unknown): number {
  if (typeof value === "number") return value;
  if (typeof value === "boolean") return value ? 13 : 17;
  if (typeof value === "string") return value.length + 19;
  if (value === undefined) return 23;
  if (value === null) return 29;
  return (value as Box).value;
}

function pack(
  a: unknown, b: unknown, c: unknown, d: unknown,
  e: unknown, f: unknown, g: unknown, h: unknown, n: number, box: Box,
): number {
  return part(a) + 2 * part(b) + 3 * part(c) + 4 * part(d)
    + 5 * part(e) + 6 * part(f) + 7 * part(g) + 8 * part(h) + 9 * n + 10 * box.value;
}

type Pack = typeof pack;

class Method {
  constructor(public offset: number) {}
  pack(
    a: unknown, b: unknown, c: unknown, d: unknown,
    e: unknown, f: unknown, g: unknown, h: unknown, n: number, box: Box,
  ): number {
    return this.offset + pack(a, b, c, d, e, f, g, h, n, box);
  }
}

class Reverse extends Method {
  override pack(
    a: unknown, b: unknown, c: unknown, d: unknown,
    e: unknown, f: unknown, g: unknown, h: unknown, n: number, box: Box,
  ): number {
    return this.offset + pack(h, g, f, e, d, c, b, a, n, box);
  }
}

class Short extends Method {
  override pack(a: unknown): number {
    return this.offset + part(a);
  }
}

function closures(offset: number): Pack[] {
  return [
    (a, b, c, d, e, f, g, h, n, box) => offset + pack(a, b, c, d, e, f, g, h, n, box),
    (a, b, c, d, e, f, g, h, n, box) => offset + pack(h, g, f, e, d, c, b, a, n, box),
    (a) => offset + part(a),
  ];
}

export function throughCalls(seed: number): number {
  const box = new Box(seed + 31);
  const methods: Method[] = [new Method(2), new Reverse(3), new Short(5)];
  const index = (((seed | 0) % 3) + 3) % 3;
  const direct = pack(seed, true, "tag", undefined, null, box, false, seed + 7, 37, box);
  const closure = closures(seed)[index]!(seed, true, "tag", undefined, null, box, false, seed + 7, 37, box);
  const method = methods[index]!.pack(seed, true, "tag", undefined, null, box, false, seed + 7, 37, box);
  return direct + 3 * closure + 5 * method;
}

export async function throughRuntime(seed: number): Promise<number> {
  return await new Promise<number>((resolve) => {
    setTimeout(() => resolve(part(seed) + part(undefined)), 1);
  });
}

// The typed control uses the same values and weights as the direct call.
function typed(
  a: number, b: boolean, c: string, d: Box | undefined,
  e: Box | null, f: Box, g: boolean, h: number, n: number, box: Box,
): number {
  return a + 2 * (b ? 13 : 17) + 3 * (c.length + 19) + 4 * (d === undefined ? 23 : 0)
    + 5 * (e === null ? 29 : 0) + 6 * f.value + 7 * (g ? 13 : 17) + 8 * h + 9 * n + 10 * box.value;
}

export function control(seed: number): number {
  const box = new Box(seed + 31);
  return typed(seed, true, "tag", undefined, null, box, false, seed + 7, 37, box);
}
