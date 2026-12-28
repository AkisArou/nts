// **`parseInt` and `parseFloat` skip every `StrWhiteSpaceChar`**: the
// `WhiteSpace` and `LineTerminator` code points `trim` removes, so the Unicode
// space separators (U+1680, U+2000 to U+200A, U+202F, U+205F, U+3000) and the
// line and paragraph separators (U+2028, U+2029) too. The runtime's scans
// stopped at the ASCII set with NBSP and the BOM, so `parseInt("\u20281")` was
// NaN: test262's `parseInt/S15.1.2.2_A2_T8` to `T10` and
// `parseFloat/S15.1.2.3_A2_T8` to `T10`, six cases on C and six on LLVM.
//
// The control, `tests/programs/parsing-skips-ascii-white-space`, differs in
// one thing: every leading space is one the scans already skipped.
//
// Found by #1849's census of the test262 records.

function space(n: number): string {
  switch (((n % 15) + 15) % 15) {
    case 0: return "\u1680";
    case 1: return "\u2000";
    case 2: return "\u2005";
    case 3: return "\u200A";
    case 4: return "\u2028";
    case 5: return "\u2029";
    case 6: return "\u202F";
    case 7: return "\u205F";
    case 8: return "\u3000";
    case 9: return "\u3000\u2028 ";
    case 10: return "\u00A0\u2009";
    case 11: return "\uFEFF\u2001";
    case 12: return "\u2003\t";
    case 13: return "\u200B";
    default: return "\u180E";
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
