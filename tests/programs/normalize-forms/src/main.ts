// `String.prototype.normalize` in its four forms, on the tables
// `compiler/unicode` generates, on every backend. Each answer is printed as
// code points so a difference names the unit.
//
// The forms are named as constants (one helper per form), chosen at run time
// (one helper that numbers the name), defaulted, and wrong: an unknown name is
// a RangeError, `null` is its `ToString` "null" and so the same, `undefined`
// is NFC, and a symbol cannot be converted -- whether the form's type says
// which it is or only its value does.

const code = (s: string) =>
  Array.from(s)
    .map((c) => (c.codePointAt(0) ?? 0).toString(16))
    .join(" ");

const FORMS = ["NFC", "NFD", "NFKC", "NFKD"];

// test262's strings: a long s with dot above, then a dot below, and a
// line of composition exclusions and singletons.
const DOTTED = "\u1E9B\u0323";
const MIXED = "\u00C5\u2ADC\u0958\u2126\u0344";

export function constants(seed: number): string {
  const tag = (seed | 0) & 1;
  return [
    code(DOTTED.normalize("NFC")),
    code(DOTTED.normalize("NFD")),
    code(DOTTED.normalize("NFKC")),
    code(DOTTED.normalize("NFKD")),
    code(MIXED.normalize("NFC")),
    code(MIXED.normalize("NFD")),
    String(tag),
  ].join(";");
}

export function chosen(seed: number): string {
  const out: string[] = [];
  for (let i = 0; i < 4; i++) {
    const form = FORMS[(i + (seed | 0)) % 4]!;
    out.push(form + "=" + code(MIXED.normalize(form)));
  }
  return out.join(";");
}

export function defaulted(seed: number): string {
  const absent: string | undefined = (seed | 0) > 1000 ? "NFD" : undefined;
  return [
    code(MIXED.normalize()),
    code(MIXED.normalize(undefined)),
    code(MIXED.normalize(absent)),
  ].join(";");
}

export function refused(seed: number): string {
  const names = ["bar", "NFC1", "nfc", ""];
  const out: string[] = [];
  for (const name of names) {
    try {
      out.push("ok " + "foo".normalize(name + ((seed | 0) > 1000 ? "x" : "")));
    } catch (e) {
      out.push((e instanceof RangeError ? "RangeError " : "other ") + (e as Error).message);
    }
  }
  try {
    // @ts-expect-error: `null` is converted, to "null", as test262 checks.
    out.push("ok " + "foo".normalize(null));
  } catch (e) {
    out.push((e instanceof RangeError ? "RangeError " : "other ") + (e as Error).message);
  }
  const symbol = Symbol("form");
  try {
    // @ts-expect-error: a symbol has no `ToString`, as test262 checks.
    out.push("ok " + "foo".normalize(symbol));
  } catch (e) {
    out.push(e instanceof TypeError ? "TypeError" : "other");
  }
  return out.join(";");
}

// A form whose type is not known here is decided by what it holds:
// `undefined` is NFC, a symbol is a TypeError, and anything else converts as
// `String` does -- an array by its elements, a number by its digits.
function anyForm(form: any): string {
  return code(MIXED.normalize(form));
}

export function erased(seed: number): string {
  const late = (seed | 0) > 1000;
  const forms: any[] = [
    undefined,
    "NFD",
    late ? "NFC" : "NFKC",
    ["NFKD"],
    late ? "NFC" : 42,
    null,
    Symbol("form"),
  ];
  const out: string[] = [];
  for (const form of forms) {
    try {
      out.push("ok " + anyForm(form));
    } catch (e) {
      const kind =
        e instanceof RangeError ? "RangeError " : e instanceof TypeError ? "TypeError " : "other ";
      out.push(kind + (e as Error).message);
    }
  }
  return out.join(";");
}

// Hangul is arithmetic: a syllable splits into its jamo and they rejoin,
// including an LV syllable followed by a trailing consonant.
export function hangul(seed: number): string {
  const tag = (seed | 0) & 1;
  const syllable = "\uD55C\uAE00";
  const jamo = "\u1112\u1161\u11AB";
  const lv = "\uAC00\u11A8";
  return [
    code(syllable.normalize("NFD")),
    code(jamo.normalize("NFC")),
    code(lv.normalize("NFC")),
    code("\u3131".normalize("NFKC")),
    String(tag),
  ].join(";");
}

// Marks reorder by their combining class, astral marks included, and a
// lone surrogate passes through as itself.
export function ordering(seed: number): string {
  const tag = (seed | 0) & 1;
  return [
    code("a\u0301\u0323".normalize("NFC")),
    code("a\u0301\u0323".normalize("NFD")),
    code("q\u0307\u0323".normalize("NFC")),
    code("\u{1D15E}".normalize("NFC")),
    code("\u{1D15F}".normalize("NFD")),
    code("x\uD800y\u0301".normalize("NFC")),
    code("\uDC00\u0301".normalize("NFD")),
    String(tag),
  ].join(";");
}

// Compatibility: ligatures, full width, superscripts and fractions.
export function compatibility(seed: number): string {
  const tag = (seed | 0) & 1;
  const text = "\uFB01\uFF21\u00B2\u00BD\u2460\u3392\u01C4";
  return [
    code(text.normalize("NFKC")),
    code(text.normalize("NFKD")),
    code(text.normalize("NFC")),
    String(tag),
  ].join(";");
}

// Text already normal answers itself, at every width.
export function unchanged(seed: number): string {
  const ascii = "plain text " + String(seed | 0);
  const latin1 = "caf\u00E9 na\u00EFve " + String(seed | 0);
  const greek = "\u03B1\u03C3\u03C4\u03AD\u03C1\u03B9 " + String(seed | 0);
  const out: string[] = [];
  for (const form of FORMS) {
    out.push(
      form +
        (ascii.normalize(form) === ascii ? "=" : "!") +
        (latin1.normalize(form) === latin1 ? "=" : "!") +
        (greek.normalize(form) === greek ? "=" : "!"),
    );
  }
  return out.join(";");
}
