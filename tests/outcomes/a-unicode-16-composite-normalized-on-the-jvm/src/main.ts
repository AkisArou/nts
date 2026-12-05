// run: check
// backend: jvm
//
// A guard: `normalize` on the JVM answers at the Unicode version the compiler
// pins, as node does. It ran on `java.text.Normalizer`, which carries the
// JDK's own tables (JDK 21's are Unicode 15.1, node's 17.0) and left a
// composite Unicode 16 added decomposed: NFC answered two code points where
// node answers one. The runtime now normalizes on tables printed from
// compiler/unicode's model (runtime/jvm's NtsNormalize). The control is this
// program on the default backend.

const code = (s: string) =>
  Array.from(s)
    .map((c) => (c.codePointAt(0) ?? 0).toString(16))
    .join(" ");

// Kirat Rai (Unicode 16): U+16D63 then U+16D67 composes to U+16D69, and
// U+16D67 twice to U+16D68; NFD takes U+16D69 back apart. Tables that
// predate the script leave each of these as written.
export function composed(seed: number): string {
  const tag = (seed | 0) & 1;
  return [
    code("\u{16D63}\u{16D67}".normalize("NFC")),
    code("\u{16D67}\u{16D67}".normalize("NFC")),
    code("\u{16D69}".normalize("NFD")),
    String(tag),
  ].join(";");
}
