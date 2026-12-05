// run: check
// backend: jvm
//
// `normalize` on the JVM is `java.text.Normalizer`, which carries the JDK's
// own Unicode tables: JDK 21's are Unicode 15.1, and node's (and the C and
// LLVM programs', generated from compiler/unicode's pinned UCD) are 17.0. A
// composite Unicode 16 added is left decomposed on the JVM: NFC answers its
// two code points where node answers one. The JVM's own normalization
// tables are held with the JVM foundation work (#551). The control is this
// program on the default backend, which agrees.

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
