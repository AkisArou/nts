interface Config {
  title: string;
  tags: string[];
  limits: { min: number | undefined; max: number | undefined };
  tail: { answer: number };
}

function config(seed: number): Config {
  const limits = { min: seed > 0 ? seed : undefined, max: seed > 1 ? seed + 1 : undefined };
  return {
    title: "é雪🙂\n\"{},:",
    tags: seed < 0 ? [] : ["a", "β", "c"],
    limits,
    tail: { answer: seed },
  };
}

export function compact(seed: number): string {
  return JSON.stringify(config(seed));
}

export function zero(seed: number): string {
  return JSON.stringify(config(seed), null, 0);
}

export function fixed(seed: number): string {
  const value = config(seed);
  return JSON.stringify(value, null, 1) + "|" +
    JSON.stringify(value, null, 2) + "|" +
    JSON.stringify(value, null, 10) + "|" +
    JSON.stringify(value, null, 11);
}

export function dynamic(seed: number): string {
  return JSON.stringify(config(seed), null, seed);
}

export function textGap(seed: number): string {
  return JSON.stringify(config(seed), null, "界_0123456789");
}

export function deep(seed: number): string {
  const value = { a: { b: { c: { d: { e: { f: { g: { h: { i: { j: seed } } } } } } } } } };
  return JSON.stringify(value, null, 2);
}

export function tuple(seed: number): string {
  const value: [number, string[]] = [seed, ["a", "β", "c"]];
  return JSON.stringify(value, null, 2);
}

export function table(seed: number): string {
  const value: Record<string, number> = {};
  if (seed > 0) value["first"] = seed;
  if (seed > 1) value["second"] = seed + 1;
  return JSON.stringify(value, null, 2);
}

export function widened(seed: number): string {
  const rows: number[][] = [[1, 2], [3]];
  const wide: unknown[] = rows[0];
  wide[1] = seed > 0 ? "text" : 7;
  return JSON.stringify(rows, null, 2);
}

// expect-ir: all: no call.extern(nts_json_indent) in compact
// expect-ir: all: no call.extern(nts_json_indent) in zero
// expect-ir: all: no call.extern(nts_json_indent) in fixed
// expect-ir: all: count call.extern(nts_json_indent) in dynamic == 1
// expect-ir: all: count call.extern(nts_json_indent) in textGap == 1
// expect-ir: all: count call.extern(nts_json_indent) in deep == 1
// expect-ir: all: no call.extern(nts_json_indent) in tuple
// expect-ir: all: no call.extern(nts_json_indent) in table
// expect-ir: all: count call.extern(nts_json_indent) in widened == 1
