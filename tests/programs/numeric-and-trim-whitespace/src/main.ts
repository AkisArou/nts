function acceptsSpace(space: string): boolean {
  const edges = space + "17" + space;
  return parseInt(space + "-17tail", 10) === -17 &&
    parseInt(space + "+0x11tail") === 17 &&
    parseInt(space + "+11tail", 16) === 17 &&
    parseFloat(space + "-.5tail") === -0.5 &&
    parseFloat(space + "+Infinity") === Infinity &&
    Number(edges) === 17 &&
    edges.trim() === "17" &&
    edges.trimStart() === "17" + space &&
    edges.trimEnd() === space + "17" &&
    (space + "Ā" + space).trim() === "Ā";
}

function acceptsOnlySpace(space: string): boolean {
  return Number.isNaN(parseInt(space, 10)) &&
    Number.isNaN(parseFloat(space)) &&
    Number(space) === 0 &&
    space.trim() === "";
}

// Narrow input and the no-whitespace branch of the same parsing and trim calls.
export function asciiControl(): boolean {
  return acceptsSpace("") && acceptsSpace(" \t\r\n\v\f\u00A0") &&
    acceptsOnlySpace(" \t\r\n\v\f\u00A0");
}

export function everyWhitespaceCodeUnit(): number {
  const spaces = [
    "\u0009", "\u000A", "\u000B", "\u000C", "\u000D", "\u0020", "\u00A0",
    "\u1680", "\u2000", "\u2001", "\u2002", "\u2003", "\u2004", "\u2005",
    "\u2006", "\u2007", "\u2008", "\u2009", "\u200A", "\u2028", "\u2029",
    "\u202F", "\u205F", "\u3000", "\uFEFF",
  ];
  for (let i = 0; i < spaces.length; i++) {
    const space = spaces[i]!;
    if (!acceptsSpace(space) || !acceptsSpace(space + space) ||
        !acceptsSpace("\t" + space + "\u00A0") ||
        !acceptsSpace("\u2009" + space + "\n") ||
        !acceptsOnlySpace(space + space)) {
      return i + 1;
    }
  }
  return 0;
}

export function nonWhitespaceAndEmptyPrefixes(): boolean {
  return Number.isNaN(parseInt("\u180E17", 10)) &&
    Number.isNaN(parseFloat("\u200B17")) &&
    Number.isNaN(Number("\u008517")) &&
    "\u180E\u200B17\u0085".trim() === "\u180E\u200B17\u0085" &&
    Number.isNaN(parseInt(" +", 10)) &&
    Number.isNaN(parseInt("- 17", 10)) &&
    1 / parseInt("-0tail", 10) === -Infinity;
}

export function decimalPrefixLength(trailing: string): boolean {
  return parseInt("123456789012345tail" + trailing, 10) === 123456789012345 &&
    parseInt(" -1234567890123456tail" + trailing, 10) === -1234567890123456 &&
    parseInt(" +90000000000000000tail" + trailing, 10) === 90000000000000000;
}
