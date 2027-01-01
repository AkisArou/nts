/**
 * True for a code point drawn two columns wide.
 *
 * The ranges are node's, partially derived from
 * https://www.unicode.org/Public/UNIDATA/EastAsianWidth.txt.
 */
export function isFullWidthCodePoint(code: number): boolean {
  return code >= 0x1100 && (
    code <= 0x115f || // Hangul Jamo
    code === 0x2329 || // LEFT-POINTING ANGLE BRACKET
    code === 0x232a || // RIGHT-POINTING ANGLE BRACKET
    // CJK Radicals Supplement .. Enclosed CJK Letters and Months
    (code >= 0x2e80 && code <= 0x3247 && code !== 0x303f) ||
    // Enclosed CJK Letters and Months .. CJK Unified Ideographs Extension A
    (code >= 0x3250 && code <= 0x4dbf) ||
    // CJK Unified Ideographs .. Yi Radicals
    (code >= 0x4e00 && code <= 0xa4c6) ||
    // Hangul Jamo Extended-A
    (code >= 0xa960 && code <= 0xa97c) ||
    // Hangul Syllables
    (code >= 0xac00 && code <= 0xd7a3) ||
    // CJK Compatibility Ideographs
    (code >= 0xf900 && code <= 0xfaff) ||
    // Vertical Forms
    (code >= 0xfe10 && code <= 0xfe19) ||
    // CJK Compatibility Forms .. Small Form Variants
    (code >= 0xfe30 && code <= 0xfe6b) ||
    // Halfwidth and Fullwidth Forms
    (code >= 0xff01 && code <= 0xff60) ||
    (code >= 0xffe0 && code <= 0xffe6) ||
    // Kana Supplement
    (code >= 0x1b000 && code <= 0x1b001) ||
    // Enclosed Ideographic Supplement
    (code >= 0x1f200 && code <= 0x1f251) ||
    // Miscellaneous Symbols and Pictographs .. Emoticons
    (code >= 0x1f300 && code <= 0x1f64f) ||
    // CJK Unified Ideographs Extension B .. Tertiary Ideographic Plane
    (code >= 0x20000 && code <= 0x3fffd)
  );
}

/** True for a code point that occupies no column: controls and combining marks. */
export function isZeroWidthCodePoint(code: number): boolean {
  return code <= 0x1f || // C0 control codes
    (code >= 0x7f && code <= 0x9f) || // C1 control codes
    (code >= 0x300 && code <= 0x36f) || // Combining Diacritical Marks
    (code >= 0x200b && code <= 0x200f) || // Modifying Invisible Characters
    (code >= 0x20d0 && code <= 0x20ff) || // Combining marks for symbols
    (code >= 0xfe00 && code <= 0xfe0f) || // Variation Selectors
    (code >= 0xfe20 && code <= 0xfe2f) || // Combining Half Marks
    (code >= 0xe0100 && code <= 0xe01ef); // Variation Selectors Supplement
}

/** Node's column measure after any terminal styling has been removed. */
export function measureStringWidth(str: string): number {
  // Printed ASCII needs neither normalization nor a code-point walk.
  let ascii = 0;
  while (ascii < str.length) {
    const code = str.charCodeAt(ascii);
    if (code < 32 || code > 126) break;
    ascii++;
  }
  if (ascii === str.length) return ascii;
  let width = 0;
  str = str.normalize("NFC");
  for (const char of str) {
    // A `for ... of` string element is never empty. Keep the standard
    // library's wider `number | undefined` result explicit instead of
    // asserting that invariant away.
    const code = char.codePointAt(0);
    if (code === undefined) {
      continue;
    }
    if (isFullWidthCodePoint(code)) {
      width += 2;
    } else if (!isZeroWidthCodePoint(code)) {
      width++;
    }
  }

  return width;
}
