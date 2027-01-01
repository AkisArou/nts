// How many terminal columns a string occupies, from node v24.20.0
// `lib/internal/util/inspect.js`.
//
// Not the same as `String.length`: a CJK ideograph is one code unit wide in
// memory and two columns wide on screen, a combining accent is zero, and an
// ANSI colour sequence is several code units and no columns at all. Anything
// that draws a box around text -- `console.table`, `util.inspect`'s line
// breaking -- gets the box wrong if it counts code units.
//
// Node delegates to ICU when it has it and falls back to the ranges below when
// it does not. We have no ICU, so the fallback is the implementation; it is
// node's own code and node ships it to every no-intl build.

import { stripVTControlCharacters } from "./main.ts";

import { measureStringWidth } from "./width-columns.ts";

export { isFullWidthCodePoint, isZeroWidthCodePoint } from "./width-columns.ts";

/**
 * Columns required to display `str`.
 *
 * NFC first, so that `e` followed by a combining acute counts as the one
 * column the composed `é` occupies rather than the one-plus-zero it would
 * decomposed -- the same answer, but only because the zero-width table is
 * right; normalising makes it right for the marks the table omits too.
 */
export function getStringWidth(str: string, removeControlChars = true): number {
  return measureStringWidth(removeControlChars ? stripVTControlCharacters(str) : str);
}
