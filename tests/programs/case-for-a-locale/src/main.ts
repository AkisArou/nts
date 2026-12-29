// `toLocaleLowerCase` and `toLocaleUpperCase` for the four languages whose
// letters change case by rules of their own: Azerbaijani and Turkish keep the
// dot of `i` apart from `ı`, Lithuanian keeps it under an accent, and Greek
// uppercase drops accents. `control` is the same text for a language with no
// rules, where both forms are `toLowerCase` and `toUpperCase`.
//
// The locale is written as a constant (decided by the compiler), chosen at run
// time (read by the runtime), absent, in an array, and malformed. No answer
// here depends on the machine's own locale: the calls that could read it
// convert only `A`, which every language converts alike. The host's locale is
// `the_host_locale_answers_only_an_empty_list` in `tooling/cli/tests/build.rs`.

const code = (s: string) =>
  Array.from(s)
    .map((c) => (c.codePointAt(0) ?? 0).toString(16))
    .join(" ");

const both = (s: string, locale: string) =>
  code(s.toLocaleLowerCase(locale)) + "/" + code(s.toLocaleUpperCase(locale));

// Dotted and dotless i, with and without a combining dot and an accent.
const DOTS = "Iiİı I\u0307 I\u0323\u0307 I\u0301\u0307 i\u0307 Ìį";
// Accents, a dialytika the uppercase adds, iota subscripts and a lone eta.
const GREEK = "άϊΐ μαΐου Μάιος ᾳᾼ ή ήτα Ωδή Σ ΑΣ α\u0308\u0301";

export function constants(seed: number): string {
  const s = DOTS + String.fromCharCode(0x41 + ((seed | 0) & 7));
  return [
    code(s.toLocaleLowerCase("tr")),
    code(s.toLocaleUpperCase("az-AZ")),
    code(s.toLocaleLowerCase("lt")),
    code(s.toLocaleUpperCase("lt-LT")),
    code(GREEK.toLocaleUpperCase("el")),
    code(GREEK.toLocaleLowerCase("el")),
  ].join(";");
}

export function control(seed: number): string {
  const s = DOTS + String.fromCharCode(0x41 + ((seed | 0) & 7));
  return [
    code(s.toLocaleLowerCase("en")),
    code(s.toLocaleUpperCase("en-US")),
    code(GREEK.toLocaleUpperCase("de")),
    code(GREEK.toUpperCase()),
  ].join(";");
}

export function chosen(seed: number): string {
  const locales = ["TR", "aze", "lt-LT", "el-polyton", "und", "tr-Latn-TR-u-co-search", "azb"];
  const locale = locales[(seed | 0) & 3]!;
  const out = [both(DOTS + GREEK, locale)];
  for (const each of locales) out.push(both("Iiά", each));
  return out.join(";");
}

function optional(s: string, locale?: string): string {
  return s.toLocaleLowerCase(locale) + s.toLocaleUpperCase(locale);
}

export function absent(seed: number): string {
  const s = "Aa" + String(seed | 0);
  return [
    s.toLocaleLowerCase(),
    s.toLocaleUpperCase(),
    s.toLocaleUpperCase(undefined),
    optional(s),
    optional("Ii", "tr"),
  ].join(";");
}

function listed(s: string, locales: string[]): string {
  return s.toLocaleLowerCase(locales) + s.toLocaleUpperCase(locales);
}

export function lists(seed: number): string {
  const second = (seed | 0) > 1000 ? "az" : "bad_tag";
  // Only the first locale is read, so the malformed second one is no error.
  return [listed("Ii", ["tr", second]), listed("Ii", ["en", "tr"]), listed("Aa", [])].join(";");
}

export function malformed(seed: number): string {
  const tail = (seed | 0) > 1000 ? "x" : "";
  const out: string[] = [];
  for (const tag of ["", "tr_TR", "tr-", "root", "x-tr", "tr-a-bb-a-cc", "tr-u", "tr-1ab"]) {
    try {
      out.push("ok " + both("I", tag + tail));
    } catch (e) {
      out.push(e instanceof RangeError ? "RangeError " + e.message : "another error");
    }
  }
  try {
    out.push(listed("I", ["bad_tag"]));
  } catch (e) {
    out.push(e instanceof RangeError ? "RangeError " + e.message : "another error");
  }
  return out.join(";");
}

export function unchanged(seed: number): string {
  // Nothing to convert: the string itself comes back and stays usable.
  const s = "ı" + String(seed | 0);
  const lower = s.toLocaleLowerCase("tr");
  const greek = ("ΑΒΓ" + String(seed | 0)).toLocaleUpperCase("el");
  return lower + greek + s + String(lower === s);
}
