// Keep the width of the whole copy independent of the order of its parts.
function text(left: string, middle: string, right: string): string {
  return left + middle + right;
}

export function demo(seed: number): number {
  const x = `x${seed}`;
  const narrow = text(x, "yz", "!");
  const wideMiddle = text(x, "\u03a9", "!");
  const wideFirst = text("\u03a9", x, "!");
  const emptyFirst = text("", "\u03a9", x);
  const emptyMiddle = text("\u03a9", "", x);
  const emptyLast = text(x, "\u03a9", "");
  // Include all cases in the result and read across the width transitions.
  console.log("parts", narrow, wideMiddle, wideFirst, emptyFirst, emptyMiddle, emptyLast);
  return narrow.length + wideMiddle.charCodeAt(x.length)
    + wideFirst.charCodeAt(0) + emptyFirst.length
    + emptyMiddle.charCodeAt(0) + emptyLast.charCodeAt(x.length);
}
