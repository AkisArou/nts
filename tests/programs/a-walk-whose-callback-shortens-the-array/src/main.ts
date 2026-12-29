// A callback that removes elements leaves the walk indices the array no longer
// has, which `forEach` and its kin do not visit and `find` visits as
// `undefined`. The control's callbacks remove nothing.

function values(seed: number): (number | string)[] {
  return [seed, `s${seed}`, seed + 2, "last"];
}

export function visits(seed: number): string {
  const each = values(seed);
  const seen: string[] = [];
  each.forEach((value, index) => {
    seen.push(`${index}:${value}`);
    if (index === 0) each.splice(0, 1);
  });
  const some = values(seed);
  const found = some.some((value) => {
    some.pop();
    return value === "last";
  });
  return `${seen} ${each} ${found} ${some}`;
}

export function results(seed: number): string {
  const kept = values(seed);
  const filtered = kept.filter(() => {
    kept.pop();
    return true;
  });
  const mapped = values(seed);
  const wide: unknown[] = mapped.map((value): unknown => {
    mapped.pop();
    return value;
  });
  let present = 0;
  wide.forEach(() => {
    present++;
  });
  const folded = values(seed);
  const text = folded.reduce<string>((sum, value) => {
    folded.shift();
    return `${sum}${value};`;
  }, "");
  return `${filtered} ${wide.length} ${present} ${3 in wide} ${wide.join("|")} ${text}`;
}

export function finds(seed: number): string {
  const list: unknown[] = values(seed);
  const at = list.findIndex((value) => {
    list.splice(1);
    return value === undefined;
  });
  return `${at} ${list}`;
}
