package nts.rt;

import java.text.Normalizer;
import java.util.Locale;

/**
 * `toLocaleLowerCase` and `toLocaleUpperCase`: the port of the C runtime's
 * locale rules (`nts_runtime_part_locale.h`, `nts_unicode.c`).
 *
 * The JDK applies SpecialCasing.txt's lines for Azerbaijani, Turkish and
 * Lithuanian. It has no Greek uppercase, which is CLDR's `el-Upper` and is
 * written here.
 */
public final class NtsLocaleCase {
    private NtsLocaleCase() {}

    /** The casing of a language: the C runtime's `NTS_CASING_*`. */
    private static final int ROOT = 0;
    private static final int TURKIC = 1;
    private static final int LITHUANIAN = 2;
    private static final int GREEK = 3;

    private static final Locale[] LOCALES = {
        Locale.ROOT, new Locale("tr"), new Locale("lt"), Locale.ROOT,
    };

    public static String lower(String s, double casing) {
        return paired(withSigmas(s).toLowerCase(LOCALES[(int) casing]), false);
    }

    public static String upper(String s, double casing) {
        switch ((int) casing) {
            case GREEK: return paired(greekUpper(s), true);
            case LITHUANIAN: return paired(withoutDots(s).toUpperCase(LOCALES[LITHUANIAN]), true);
            default: return paired(s.toUpperCase(LOCALES[(int) casing]), true);
        }
    }

    /**
     * The case pairs Unicode 16 and 17 added -- the first capital, the first
     * small letter, how many -- which JDK 21 and its Unicode 15 lack. A JDK
     * that has them leaves nothing here to map.
     */
    private static final int[][] PAIRS = {
        {0x1c89, 0x1c8a, 1}, {0xa7cb, 0x0264, 1}, {0xa7cc, 0xa7cd, 1}, {0xa7ce, 0xa7cf, 1},
        {0xa7d2, 0xa7d3, 1}, {0xa7d4, 0xa7d5, 1}, {0xa7da, 0xa7db, 1}, {0xa7dc, 0x019b, 1},
        {0x10d50, 0x10d70, 22}, {0x16ea0, 0x16ebb, 25},
    };

    private static int pair(int c, boolean upper) {
        for (int[] run : PAIRS) {
            int at = c - run[upper ? 1 : 0];
            if (at >= 0 && at < run[2]) { return run[upper ? 0 : 1] + at; }
        }
        return c;
    }

    private static String paired(String s, boolean upper) {
        StringBuilder out = null;
        for (int at = 0; at < s.length(); at++) {
            char unit = s.charAt(at);
            if (unit < 0x019b) { continue; }
            int c = s.codePointAt(at);
            int other = pair(c, upper);
            if (other != c) {
                if (out == null) { out = new StringBuilder(s); }
                // One unit for one, and two for two: a pair is of one plane.
                out.setCharAt(at, Character.isBmpCodePoint(other) ? (char) other : Character.highSurrogate(other));
                if (!Character.isBmpCodePoint(other)) { out.setCharAt(at + 1, Character.lowSurrogate(other)); }
            }
            at += Character.charCount(c) - 1;
        }
        return out == null ? s : out.toString();
    }

    /**
     * Each capital sigma as the small one its place takes: final after a cased
     * letter and before none (Final_Sigma). The JDK asks an older table which
     * letters are cased.
     */
    private static String withSigmas(String s) {
        int at = s.indexOf('\u03a3');
        if (at < 0) { return s; }
        StringBuilder out = new StringBuilder(s);
        for (; at >= 0; at = s.indexOf('\u03a3', at + 1)) {
            out.setCharAt(at, casedPrecedes(s, at) && !casedFollows(s, at + 1) ? '\u03c2' : '\u03c3');
        }
        return out.toString();
    }

    private static boolean casedPrecedes(String s, int at) {
        while (at > 0) {
            int c = s.codePointBefore(at);
            if (!isCaseIgnorable(c)) { return isCased(c); }
            at -= Character.charCount(c);
        }
        return false;
    }

    /**
     * Lithuanian's uppercase drops the dot written after a letter that has one
     * of its own (SpecialCasing.txt's After_Soft_Dotted). The JDK knows the
     * ones Lithuanian writes; these are the rest of Unicode's Soft_Dotted.
     */
    private static String withoutDots(String s) {
        if (s.indexOf('\u0307') < 0) { return s; }
        StringBuilder out = new StringBuilder(s.length());
        boolean dotted = false;
        for (int at = 0; at < s.length(); at += Character.charCount(s.codePointAt(at))) {
            int c = s.codePointAt(at);
            if (dotted && c == 0x0307) { continue; }
            // A mark that is not written above leaves the letter's dot next.
            dotted = otherSoftDotted(c) || (dotted && besideTheDot(c));
            out.appendCodePoint(c);
        }
        return out.toString();
    }

    private static boolean otherSoftDotted(int c) {
        if (c >= 0x1d400 && c < 0x1d6a4) {
            // Mathematical italic, bold, script and the rest: `a` to `z` every
            // 52, with `i` and `j` the ninth and tenth.
            int letter = (c - 0x1d400) % 52;
            return letter == 34 || letter == 35;
        }
        switch (c) {
            case 0x0249: case 0x029d: case 0x02b2: case 0x03f3: case 0x1d62: case 0x1d96: case 0x1da4:
            case 0x1da8: case 0x2071: case 0x2148: case 0x2149: case 0x2c7c: case 0x1df1a: case 0x1e04c:
            case 0x1e04d: case 0x1e068:
                return true;
            default:
                return false;
        }
    }

    /** Whether `c` is a mark of a class other than U+0307's: normalizing orders the two. */
    private static boolean besideTheDot(int c) {
        if (Character.getType(c) != Character.NON_SPACING_MARK) { return false; }
        String mark = Normalizer.normalize(new String(Character.toChars(c)), Normalizer.Form.NFD);
        return mark.length() == Character.charCount(c)
            && (!Normalizer.isNormalized("\u0307" + mark, Normalizer.Form.NFD)
                || !Normalizer.isNormalized(mark + "\u0307", Normalizer.Form.NFD));
    }

    /** The casing of a tag, or -1 for one that is not well formed. */
    public static double ofLocale(String tag) {
        Tag reader = new Tag(tag);
        String language = reader.now;
        return reader.isValid() ? ofLanguage(language) : -1;
    }

    /** The casing of the host's own locale, which an empty list means. */
    public static double ofHost() {
        return ofLanguage(Locale.getDefault().getLanguage());
    }

    private static int ofLanguage(String language) {
        switch (language) {
            case "az": case "aze": case "azj": case "tr": case "tur": return TURKIC;
            case "lt": case "lit": return LITHUANIAN;
            case "el": case "ell": case "gre": return GREEK;
            default: return ROOT;
        }
    }

    /** UTS #35's `unicode_locale_id`, read one lowercase subtag at a time. */
    private static final class Tag {
        private final String text;
        private int next;
        private boolean valid = true;
        /** The subtag the grammar is looking at; empty past the last. */
        String now;

        Tag(String text) {
            this.text = text;
            advance();
        }

        private void advance() {
            int at = next;
            StringBuilder subtag = new StringBuilder(8);
            for (; next < text.length() && text.charAt(next) != '-'; next++) {
                char c = text.charAt(next);
                if (c >= 'A' && c <= 'Z') { c += 0x20; }
                valid &= isDigit(c) || (c >= 'a' && c <= 'z');
                if (subtag.length() <= 8) { subtag.append(c); }
            }
            if (at <= text.length() && (subtag.length() == 0 || subtag.length() > 8)) { valid = false; }
            next++;
            now = subtag.toString();
        }

        private static boolean isDigit(char c) { return c >= '0' && c <= '9'; }

        private boolean alpha(int low, int high) {
            for (int at = 0; at < now.length(); at++) {
                if (isDigit(now.charAt(at))) { return false; }
            }
            return now.length() >= low && now.length() <= high;
        }

        private boolean region() {
            return alpha(2, 2) || (now.length() == 3
                && isDigit(now.charAt(0)) && isDigit(now.charAt(1)) && isDigit(now.charAt(2)));
        }

        private boolean variant() {
            return (now.length() >= 5 && now.length() <= 8) || (now.length() == 4 && isDigit(now.charAt(0)));
        }

        private boolean language() {
            if (!alpha(2, 3) && !alpha(5, 8)) { return false; }
            advance();
            if (alpha(4, 4)) { advance(); }
            if (region()) { advance(); }
            java.util.HashSet<String> seen = new java.util.HashSet<>();
            while (variant()) {
                if (!seen.add(now)) { return false; }
                advance();
            }
            return true;
        }

        private boolean run(int low) {
            boolean any = false;
            while (now.length() >= low) {
                any = true;
                advance();
            }
            return any;
        }

        private boolean unicodeExtension() {
            boolean any = run(3);
            while (now.length() == 2) {
                if (isDigit(now.charAt(1))) { return false; }
                any = true;
                advance();
                run(3);
            }
            return any;
        }

        private boolean transformExtension() {
            boolean any = false;
            if (alpha(2, 8)) {
                any = true;
                if (!language()) { return false; }
            }
            while (now.length() == 2) {
                if (isDigit(now.charAt(0)) || !isDigit(now.charAt(1))) { return false; }
                any = true;
                advance();
                if (!run(3)) { return false; }
            }
            return any;
        }

        boolean isValid() {
            if (!language()) { return false; }
            java.util.HashSet<String> seen = new java.util.HashSet<>();
            while (now.length() == 1) {
                String singleton = now;
                if (!seen.add(singleton)) { return false; }
                advance();
                boolean taken;
                switch (singleton) {
                    case "u": taken = unicodeExtension(); break;
                    case "t": taken = transformExtension(); break;
                    case "x": taken = run(1); break;
                    default: taken = run(2); break;
                }
                if (!taken) { return false; }
                if (singleton.equals("x")) { break; }
            }
            return valid && now.isEmpty();
        }
    }

    // What a Greek letter or a mark on it says, above the letter's ten-bit
    // capital: `compiler/unicode`'s `GREEK_LETTER`, and two for marks alone.
    private static final int CAPITAL = 0x03ff;
    private static final int VOWEL = 0x1000;
    private static final int ACCENT = 0x2000;
    private static final int DIALYTIKA = 0x4000;
    private static final int YPOGEGRAMMENI = 0x8000;
    private static final int COMBINING_DIALYTIKA = 0x10000;
    private static final int DROPPED = 0x20000;

    /** A Greek letter's capital and flags, or 0: `compiler/unicode`'s `greek_letter`. */
    private static int greekLetter(int c) {
        if (c == 0x2126) { return 0x03a9 | VOWEL; }
        if (c < 0x0370 || (c > 0x03ff && c < 0x1f00) || c > 0x1fff) { return 0; }
        if (Character.UnicodeScript.of(c) != Character.UnicodeScript.GREEK) { return 0; }
        String parts = Normalizer.normalize(String.valueOf((char) c), Normalizer.Form.NFD);
        char base = parts.charAt(0);
        if (!Character.isLetter(c) && !Character.isLetter(base)) { return 0; }
        int flags = 0;
        for (int at = 1; at < parts.length(); at++) {
            switch (parts.charAt(at)) {
                case 0x0300: case 0x0301: case 0x0342: flags |= ACCENT; break;
                case 0x0308: flags |= DIALYTIKA; break;
                case 0x0345: flags |= YPOGEGRAMMENI; break;
                case 0x0304: case 0x0306: case 0x0313: case 0x0314: break;
                default: return 0;
            }
        }
        int capital = Character.toUpperCase(base);
        if (capital < 0x0370 || capital > 0x03ff) { return 0; }
        switch (capital) {
            case 0x0391: case 0x0395: case 0x0397: case 0x0399: case 0x039f: case 0x03a5: case 0x03a9:
                flags |= VOWEL;
                break;
            default:
        }
        return flags | capital;
    }

    private static int greekMark(char c) {
        switch (c) {
            case 0x0300: case 0x0301: case 0x0342: case 0x0302: case 0x0303: case 0x0311: return ACCENT;
            case 0x0308: return COMBINING_DIALYTIKA;
            case 0x0344: return COMBINING_DIALYTIKA | ACCENT;
            case 0x0345: return YPOGEGRAMMENI;
            case 0x0304: case 0x0306: case 0x0313: case 0x0314: case 0x0343: return DROPPED;
            default: return 0;
        }
    }

    /** Final_Sigma's `Case_Ignorable`, which Character has no name for. */
    private static boolean isCaseIgnorable(int c) {
        switch (Character.getType(c)) {
            case Character.NON_SPACING_MARK: case Character.ENCLOSING_MARK: case Character.FORMAT:
            case Character.MODIFIER_LETTER: case Character.MODIFIER_SYMBOL:
                return true;
            default:
                // Word_Break MidLetter, MidNumLet and Single_Quote.
                switch (c) {
                    case '\'': case '.': case ':': case 0x00b7: case 0x0387: case 0x055f: case 0x05f4:
                    case 0x2018: case 0x2019: case 0x2024: case 0x2027: case 0xfe13: case 0xfe52:
                    case 0xfe55: case 0xff07: case 0xff0e: case 0xff1a:
                        return true;
                    default:
                        return false;
                }
        }
    }

    private static boolean isCased(int c) {
        // A letter without case since Unicode 17, a small one to the JDK.
        if (c == 0x0295) { return false; }
        return Character.isUpperCase(c) || Character.isLowerCase(c) || Character.isTitleCase(c)
            || pair(c, true) != c || pair(c, false) != c;
    }

    private static boolean casedFollows(String s, int at) {
        while (at < s.length()) {
            int c = s.codePointAt(at);
            if (!isCaseIgnorable(c)) { return isCased(c); }
            at += Character.charCount(c);
        }
        return false;
    }

    /** `nts_case_greek_walk`, whose comments say what each step is for. */
    private static String greekUpper(String s) {
        final int eta = 0x0397, iota = 0x0399, upsilon = 0x03a5;
        StringBuilder out = new StringBuilder(s.length() + 8);
        boolean afterCased = false;
        int owed = 0;
        int plain = 0;
        int at = 0;
        while (at < s.length()) {
            int c = s.codePointAt(at);
            boolean cased = isCaseIgnorable(c) ? afterCased : isCased(c);
            int facts = greekLetter(c);
            int nextOwed = 0;
            int start = at;
            at += Character.charCount(c);
            if (facts != 0) {
                out.append(s.substring(plain, start).toUpperCase(Locale.ROOT));
                int capital = facts & CAPITAL;
                boolean dialytic = capital == iota || capital == upsilon;
                boolean precomposed = (facts & ACCENT) != 0;
                int iotas = (facts & YPOGEGRAMMENI) != 0 ? 1 : 0;
                if (dialytic) { facts |= owed; }
                while (at < s.length()) {
                    int mark = greekMark(s.charAt(at));
                    if (mark == 0) { break; }
                    facts |= mark;
                    if ((mark & YPOGEGRAMMENI) != 0) { iotas++; }
                    at++;
                }
                if ((facts & (VOWEL | ACCENT | DIALYTIKA)) == (VOWEL | ACCENT)) {
                    nextOwed = precomposed ? DIALYTIKA : COMBINING_DIALYTIKA;
                }
                boolean tonos = false;
                if (capital == eta && (facts & ACCENT) != 0 && iotas == 0 && !afterCased && !casedFollows(s, at)) {
                    if (precomposed) { capital = 0x0389; }
                    tonos = !precomposed;
                } else if ((facts & DIALYTIKA) != 0 && dialytic) {
                    capital = capital == iota ? 0x03aa : 0x03ab;
                    facts &= ~(DIALYTIKA | COMBINING_DIALYTIKA);
                }
                out.append((char) capital);
                if ((facts & (DIALYTIKA | COMBINING_DIALYTIKA)) != 0) { out.append('\u0308'); }
                if (tonos) { out.append('\u0301'); }
                for (; iotas > 0; iotas--) { out.append((char) iota); }
                plain = at;
            }
            afterCased = cased;
            owed = nextOwed;
        }
        if (plain == 0) { return s.toUpperCase(Locale.ROOT); }
        return out.append(s.substring(plain).toUpperCase(Locale.ROOT)).toString();
    }
}
