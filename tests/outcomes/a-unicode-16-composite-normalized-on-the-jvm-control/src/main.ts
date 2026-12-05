// run: check
//
// The control for a-unicode-16-composite-normalized-on-the-jvm: the same
// program on the default backend, whose normalization tables are generated
// from compiler/unicode's pinned UCD, the version node carries. It differs
// from the JVM fixture in the backend alone.

const code = (s: string) =>
  Array.from(s)
    .map((c) => (c.codePointAt(0) ?? 0).toString(16))
    .join(" ");

// Kirat Rai (Unicode 16): U+16D63 then U+16D67 composes to U+16D69, and
// U+16D67 twice to U+16D68; NFD takes U+16D69 back apart. A JDK whose tables
// predate the script leaves each of these as written.
export function composed(seed: number): string {
  const tag = (seed | 0) & 1;
  return [
    code("\u{16D63}\u{16D67}".normalize("NFC")),
    code("\u{16D67}\u{16D67}".normalize("NFC")),
    code("\u{16D69}".normalize("NFD")),
    String(tag),
  ].join(";");
}
