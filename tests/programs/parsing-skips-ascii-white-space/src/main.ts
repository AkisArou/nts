// The control for `tests/programs/parsing-skips-unicode-white-space`: the same
// scans after the ASCII white space, NBSP and the BOM, which they skipped
// already, and after two characters that are not white space at all.

function space(n: number): string {
  switch (((n % 15) + 15) % 15) {
    case 0: return " ";
    case 1: return "\t";
    case 2: return "\n";
    case 3: return "\r";
    case 4: return "\v";
    case 5: return "\f";
    case 6: return "\u00A0";
    case 7: return "\uFEFF";
    case 8: return "  ";
    case 9: return "\t\n ";
    case 10: return "\u00A0 ";
    case 11: return "\uFEFF\t";
    case 12: return "\r\n";
    case 13: return "x";
    default: return "_";
  }
}

/** The integer after the space, or a sentinel where nothing parsed. */
export function integerAfterSpace(n: number): number {
  const parsed = parseInt(space(n) + "-17");
  return Number.isNaN(parsed) ? -999999 : parsed;
}

/** The float after the space, or a sentinel where nothing parsed. */
export function floatAfterSpace(n: number): number {
  const parsed = parseFloat(space(n) + "2.5");
  return Number.isNaN(parsed) ? -999999 : parsed;
}

/** The space alone parses as nothing. */
export function spaceAlone(n: number): number {
  const parsed = parseInt(space(n)) + parseFloat(space(n));
  return Number.isNaN(parsed) ? -999999 : parsed;
}
