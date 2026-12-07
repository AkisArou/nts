// Vary one source of width at a time. Both passes must agree on the result.
export function widths(n: number): string {
  const mode = n & 3;
  const elements = ["left", mode === 2 ? "Ω" : "middle", "right"];
  return elements.join(mode === 1 ? "中" : mode === 3 ? "" : "|");
}

// The wide separator contributes no units to either of these answers.
export function fewerThanTwo(n: number): string {
  const elements: string[] = (n & 1) === 0 ? [] : ["one"];
  return elements.join("中");
}

// Every missing slot still has a separator on both sides, except at an end.
export function holes(n: number): string {
  const elements = new Array<string>(5);
  elements[1] = "first";
  elements[3] = (n & 1) === 0 ? "last" : "Ω";
  return elements.join("|");
}

export function undefinedSlot(n: number): string {
  const elements: (string | undefined)[] = ["first", undefined, "last"];
  if ((n & 1) !== 0) elements[1] = "present";
  return elements.join("|");
}

export function nullSlot(n: number): string {
  const elements: (string | null)[] = ["first", null, "last"];
  if ((n & 1) !== 0) elements[1] = "present";
  return elements.join("|");
}

// The long spans use the general copy. A late wide element must still set
// the width for every earlier narrow element and for every separator.
export function longElements(n: number): string {
  const elements: string[] = [];
  for (let i = 0; i < 21; i++) {
    elements.push("0123456789".repeat(i + 1));
  }
  elements.push((n & 1) === 0 ? "tail" : "Ω");
  return elements.join("|");
}
