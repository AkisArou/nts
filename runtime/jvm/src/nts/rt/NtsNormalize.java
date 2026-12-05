package nts.rt;

/**
 * Unicode normalization: {@code String.prototype.normalize}, all four forms.
 *
 * <p>The data is {@link NtsNormalizeTables} and {@link NtsNormalizeCompatTables},
 * printed from the compiler's Unicode model (UCD 17.0, the version the pinned
 * node reports) and checked against it by
 * {@code compiler/codegen/jvm/tests/normalize.rs}; the encoding is documented in
 * {@code compiler/unicode/build/normalization.rs}. This class is the algorithm
 * over it, and mirrors {@code runtime/c/nts_normalize.c} (and so the compiler's
 * reference, {@code nts_unicode::normalization::normalize}) step for step; the
 * same probe over every code point and NormalizationTest.txt holds both. The
 * JDK's {@code java.text.Normalizer} is not used: it carries the JDK's own
 * Unicode version (and ART's, ICU's), not the one the compiler pins.
 *
 * <p>A quick check walks the string to the first code point that may change.
 * Below the form's floor a unit is a starter the form keeps, decided by one
 * comparison that reads no table, so text that stays below it (ASCII, Latin-1
 * for NFC) never loads the tables. A string the check passes comes back as it
 * is. Otherwise the rest, from the last segment boundary before that code
 * point, is normalized one segment at a time: decompose each code point (Hangul
 * by arithmetic, the compatibility pool for NFKC and NFKD, the canonical pool
 * otherwise), cut the segment before each boundary, put each segment's marks in
 * canonical order, and compose it for NFC and NFKC.
 *
 * <p>Lone surrogates are inert starters: kept where they are, composing with
 * nothing, as in node.
 */
final class NtsNormalize {
    static final int NFC = 0;
    static final int NFD = 1;
    static final int NFKC = 2;
    static final int NFKD = 3;

    private static final int ROW_SHIFT = NtsNormalizeTables.TOP_SHIFT - NtsNormalizeTables.BLOCK_SHIFT;

    private static final int HANGUL_S = 0xAC00;
    private static final int HANGUL_L = 0x1100;
    private static final int HANGUL_V = 0x1161;
    private static final int HANGUL_T = 0x11A7;
    private static final int HANGUL_L_COUNT = 19;
    private static final int HANGUL_V_COUNT = 21;
    private static final int HANGUL_T_COUNT = 28;
    private static final int HANGUL_N_COUNT = HANGUL_V_COUNT * HANGUL_T_COUNT;
    private static final int HANGUL_COUNT = HANGUL_L_COUNT * HANGUL_N_COUNT;

    private final int form;
    private char[] out;
    private int outLength;
    private int[] segment = new int[64];
    private int segmentLength;

    private NtsNormalize(int form, int capacity) {
        this.form = form;
        this.out = new char[capacity];
    }

    /** {@code s} in {@code form}; {@code s} itself when it already is. */
    static String normalize(String s, int form) {
        int length = s.length();
        int span = span(s, form);
        if (span == length) {
            return s;
        }
        return from(s, span, form);
    }

    /** The tables' strings as one array, for the generated table classes. */
    static char[] chars(String... parts) {
        int length = 0;
        for (String part : parts) {
            length += part.length();
        }
        char[] chars = new char[length];
        int at = 0;
        for (String part : parts) {
            part.getChars(0, part.length(), chars, at);
            at += part.length();
        }
        return chars;
    }

    private static boolean composes(int form) {
        return (form & 1) == 0;
    }

    private static int floor(int form) {
        switch (form) {
            case NFC: return NtsNormalizeTables.MIN_NFC;
            case NFD: return NtsNormalizeTables.MIN_NFD;
            case NFKC: return NtsNormalizeTables.MIN_NFKC;
            default: return NtsNormalizeTables.MIN_NFKD;
        }
    }

    private static int lookup(char[] top, char[] mid, char[] data, int c) {
        if (c >= NtsNormalizeTables.TRIE_LIMIT) {
            return 0;
        }
        int row = top[c >>> NtsNormalizeTables.TOP_SHIFT] << ROW_SHIFT;
        int block = mid[row + ((c >>> NtsNormalizeTables.BLOCK_SHIFT) & ((1 << ROW_SHIFT) - 1))];
        return data[block + (c & ((1 << NtsNormalizeTables.BLOCK_SHIFT) - 1))];
    }

    private static int canonical(int c) {
        return lookup(NtsNormalizeTables.CANONICAL_TOP, NtsNormalizeTables.CANONICAL_MID,
            NtsNormalizeTables.CANONICAL_DATA, c);
    }

    private static int compat(int c) {
        return lookup(NtsNormalizeCompatTables.COMPATIBILITY_TOP, NtsNormalizeCompatTables.COMPATIBILITY_MID,
            NtsNormalizeCompatTables.COMPATIBILITY_DATA, c);
    }

    private static boolean hangul(int c) {
        return c >= HANGUL_S && c < HANGUL_S + HANGUL_COUNT;
    }

    /**
     * A segment boundary: a starter no earlier code point composes with or
     * reorders across. Pool values past the compose-only region answer no,
     * which only makes a segment longer.
     */
    private static boolean boundary(int value) {
        return value < NtsNormalizeTables.MIN_MAYBE;
    }

    /**
     * What the quick check makes of one code point at or above the floor: -1
     * when it may change under {@code form}, else its combining class.
     */
    private static int check(int c, int form) {
        if (hangul(c)) {
            return composes(form) ? 0 : -1;
        }
        if (form >= NFKC && compat(c) != 0) {
            return -1;
        }
        int v = canonical(c);
        if (v >= NtsNormalizeTables.MARK) {
            if ((v & NtsNormalizeTables.MARK_COMBINES_BACK) != 0 && composes(form)) {
                return -1;
            }
            return v & 0xFF;
        }
        if (v < NtsNormalizeTables.MIN_MAYBE) {
            return 0;
        }
        if (v < NtsNormalizeTables.MIN_DECOMPOSITION) {
            return composes(form) ? -1 : 0;
        }
        if (v >= NtsNormalizeTables.MIN_NFC_YES && v < NtsNormalizeTables.MIN_NFC_NO && composes(form)) {
            return 0;
        }
        return -1;
    }

    /** The index of the first unit that may change, or the length. */
    private static int span(String s, int form) {
        int floor = floor(form);
        int length = s.length();
        int previous = 0;
        int at = 0;
        while (at < length) {
            int c = s.charAt(at);
            if (c < floor) {
                previous = 0;
                at++;
                continue;
            }
            int width = 1;
            if (c >= 0xD800 && c < 0xDC00 && at + 1 < length) {
                int low = s.charAt(at + 1);
                if (low >= 0xDC00 && low < 0xE000) {
                    c = 0x10000 + ((c - 0xD800) << 10) + (low - 0xDC00);
                    width = 2;
                }
            }
            int cls = check(c, form);
            if (cls < 0 || (cls != 0 && cls < previous)) {
                return at;
            }
            previous = cls;
            at += width;
        }
        return length;
    }

    /** The start of the code point ending just before {@code at}. */
    private static int back(String s, int at) {
        if (at >= 2) {
            char low = s.charAt(at - 1);
            char high = s.charAt(at - 2);
            if (low >= 0xDC00 && low < 0xE000 && high >= 0xD800 && high < 0xDC00) {
                return at - 2;
            }
        }
        return at - 1;
    }

    /** Normalize from the first unit that may change ({@code span}). */
    private static String from(String s, int span, int form) {
        int length = s.length();
        int start = span;
        while (start > 0) {
            start = back(s, start);
            int c = s.codePointAt(start);
            if (hangul(c) || boundary(canonical(c))) {
                break;
            }
        }
        NtsNormalize run = new NtsNormalize(form, length + 16);
        s.getChars(0, start, run.out, 0);
        run.outLength = start;
        int at = start;
        while (at < length) {
            int c = s.codePointAt(at);
            at += Character.charCount(c);
            run.decompose(c);
        }
        if (run.segmentLength != 0) {
            run.flush();
        }
        return new String(run.out, 0, run.outLength);
    }

    private void put(int c) {
        if (outLength + 2 > out.length) {
            out = java.util.Arrays.copyOf(out, Math.max(out.length * 2, outLength + 2));
        }
        if (c >= 0x10000) {
            out[outLength++] = (char) (0xD800 + ((c - 0x10000) >>> 10));
            out[outLength++] = (char) (0xDC00 + ((c - 0x10000) & 0x3FF));
        } else {
            out[outLength++] = (char) c;
        }
    }

    /** The primary composite of {@code first} and {@code second}, or 0. */
    private static int composePair(int first, int second) {
        if (first >= HANGUL_L && first < HANGUL_L + HANGUL_L_COUNT
                && second >= HANGUL_V && second < HANGUL_V + HANGUL_V_COUNT) {
            return HANGUL_S + ((first - HANGUL_L) * HANGUL_V_COUNT + (second - HANGUL_V)) * HANGUL_T_COUNT;
        }
        if (hangul(first) && (first - HANGUL_S) % HANGUL_T_COUNT == 0
                && second > HANGUL_T && second < HANGUL_T + HANGUL_T_COUNT) {
            return first + (second - HANGUL_T);
        }
        int v = canonical(first);
        if (v == 0 || v >= NtsNormalizeTables.MARK) {
            return 0;
        }
        char[] pool = NtsNormalizeTables.CANONICAL_POOL;
        int header = pool[v];
        if ((header & NtsNormalizeTables.HAS_COMPOSITIONS) == 0) {
            return 0;
        }
        int list = v + 1 + (header & NtsNormalizeTables.LENGTH_MASK);
        int count = pool[list];
        int entry = list + 1;
        for (int i = 0; i < count; i++, entry += 3) {
            int planes = pool[entry + 2];
            int s = pool[entry] | ((planes & 0xFF) << 16);
            if (s == second) {
                return pool[entry + 1] | ((planes >>> 8) << 16);
            }
            if (s > second) {
                break;
            }
        }
        return 0;
    }

    /* A segment entry: the code point above its combining class. */
    private static int classOf(int entry) {
        return entry & 0xFF;
    }

    private static int codeOf(int entry) {
        return entry >>> 8;
    }

    /** Order, compose if the form does, and write one segment. */
    private void flush() {
        int[] items = segment;
        int length = segmentLength;
        for (int i = 1; i < length; i++) {
            int entry = items[i];
            int cls = classOf(entry);
            if (cls == 0) {
                continue;
            }
            int j = i;
            while (j > 0 && classOf(items[j - 1]) > cls) {
                items[j] = items[j - 1];
                j--;
            }
            items[j] = entry;
        }
        int kept = length;
        if (composes(form) && length > 1) {
            // `starter` is an index, or `length` for none; 256 marks a
            // segment that opens with a non-starter as blocked.
            int starter = classOf(items[0]) == 0 ? 0 : length;
            int last = starter == 0 ? 0 : 256;
            kept = 1;
            for (int i = 1; i < length; i++) {
                int entry = items[i];
                int cls = classOf(entry);
                if (starter != length && (last < cls || last == 0)) {
                    int composite = composePair(codeOf(items[starter]), codeOf(entry));
                    if (composite != 0) {
                        items[starter] = composite << 8;
                        continue;
                    }
                }
                if (cls == 0) {
                    starter = kept;
                }
                last = cls;
                items[kept++] = entry;
            }
        }
        for (int i = 0; i < kept; i++) {
            put(codeOf(items[i]));
        }
        segmentLength = 0;
    }

    /** Append one decomposed code point, cutting the segment before a boundary. */
    private void push(int c) {
        int v = canonical(c);
        if (segmentLength != 0 && boundary(v)) {
            flush();
        }
        if (segmentLength == segment.length) {
            segment = java.util.Arrays.copyOf(segment, segment.length * 2);
        }
        int cls = v >= NtsNormalizeTables.MARK ? (v & 0xFF) : 0;
        segment[segmentLength++] = (c << 8) | cls;
    }

    /** Push a pool entry's UTF-16 units as code points. */
    private void pushUnits(char[] pool, int start, int count) {
        for (int i = 0; i < count; i++) {
            int c = pool[start + i];
            if (c >= 0xD800 && c < 0xDC00 && i + 1 < count) {
                c = 0x10000 + ((c - 0xD800) << 10) + (pool[start + i + 1] - 0xDC00);
                i++;
            }
            push(c);
        }
    }

    private void decompose(int c) {
        if (hangul(c)) {
            int index = c - HANGUL_S;
            push(HANGUL_L + index / HANGUL_N_COUNT);
            push(HANGUL_V + (index % HANGUL_N_COUNT) / HANGUL_T_COUNT);
            if (index % HANGUL_T_COUNT != 0) {
                push(HANGUL_T + index % HANGUL_T_COUNT);
            }
            return;
        }
        if (form >= NFKC) {
            int k = compat(c);
            if (k != 0) {
                char[] pool = NtsNormalizeCompatTables.COMPATIBILITY_POOL;
                pushUnits(pool, k + 1, pool[k]);
                return;
            }
        }
        int v = canonical(c);
        if (v >= NtsNormalizeTables.MIN_DECOMPOSITION && v < NtsNormalizeTables.MARK) {
            char[] pool = NtsNormalizeTables.CANONICAL_POOL;
            pushUnits(pool, v + 1, pool[v] & NtsNormalizeTables.LENGTH_MASK);
            return;
        }
        push(c);
    }
}
