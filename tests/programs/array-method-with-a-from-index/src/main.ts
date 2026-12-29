// `Array#indexOf` over strings from a start index, which is what makes the
// globstar scan of `path`'s matcher advance:
//
//     while ((globstar = parts.indexOf("**", globstar + 1)) !== -1) {

function parts(seed: number): string[] {
  return ["a", "**", `b${seed}`, "**", "c"];
}

function first(from: string[]): number {
  return from.indexOf("**");
}

function next(from: string[], start: number): number {
  return from.indexOf("**", start);
}

export function control(seed: number): number {
  return first(parts(seed));
}

export function subject(seed: number): string {
  const all = parts(seed);
  let at = first(all);
  let seen = "";
  while (at !== -1) {
    seen += `${at};`;
    at = next(all, at + 1);
  }
  return `${seen} ${next(all, -2)} ${next(all, 9)}`;
}
