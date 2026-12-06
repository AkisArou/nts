package nts.rt;

/**
 * Unicode normalization: {@code String.prototype.normalize}, all four forms.
 *
 * <p>The data is {@link NtsNormalizeTables}, and for NFKC and NFKD the
 * compatibility tables {@link NtsNormalizeCompat} passes in, both printed from
 * the compiler's Unicode model (UCD 17.0, the version the pinned
 * node reports) and checked against it by
 * {@code compiler/codegen/jvm/tests/normalize.rs}; the encoding is documented in
 * {@code compiler/unicode/build/normalization.rs}. This class is the algorithm
 * over it, the same algorithm as {@code runtime/c/nts_normalize.c}, and both are
 * held to the compiler's reference ({@code nts_unicode::normalization::normalize})
 * by a probe over every code point in every form and NormalizationTest.txt. The
 * JDK's {@code java.text.Normalizer} is not used: it carries the JDK's own
 * Unicode version (and ART's, ICU's), not the one the compiler pins.
 *
 * <p>A quick check walks the string to the first code point that may change.
 * Below the form's floor a unit is a starter the form keeps, decided by one
 * comparison that reads no table, so text that stays below it (ASCII, Latin-1
 * for NFC) never loads the tables. A string the check passes comes back as it
 * is. Otherwise, from the last segment boundary before that code point, the
 * rest is written straight into the output, as ICU's normalizer does: each code
 * point decomposed (Hangul by arithmetic, the compatibility pool for NFKC and
 * NFKD, the canonical pool otherwise), each run of marks put in canonical order
 * when it ends, and for NFC and NFKC each segment composed in place when the
 * next boundary arrives. A starter that cannot change is copied without a
 * lookup below the floor, and with one above it.
 *
 * <p>NFC and NFD enter here, NFKC, NFKD and a form chosen at run time through
 * {@link NtsNormalizeCompat}, and this class never names that one or its
 * tables: an emitted program ships the compatibility classes only when its own
 * classes name them, and this class runs without them.
 *
 * <p>Lone surrogates are inert starters: kept where they are, composing with
 * nothing, as in node.
 */
public final class NtsNormalize {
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

    /*
     * The output and the state of its tail. `run` is where the run of
     * non-starters that ends the output begins (just past the last starter)
     * and `lastClass` the highest class in it; a mark that arrives below that
     * sets `unsorted`, and the run is put in canonical order -- a stable sort
     * by class -- once, before anything follows it, which keeps a long run in
     * reverse order linear. `segment` (NFC and NFKC) is where the segment being
     * built begins; it is composed in place when the next boundary arrives,
     * and at the end.
     */
    /*
     * While `pending` (NFC and NFKC), nothing has differed yet: `units` holds
     * only the segment being built, `source` up to `base` is what came before
     * it, and each segment, once composed, is compared with the input it came
     * from and dropped when equal. The first that differs makes the output
     * real (`materialize`). `here` is where the code point being decomposed
     * starts in the input, and `mark` the output's length then.
     */
    private final int form;
    private final String source;
    private char[] units;
    private int length;
    private int run;
    private int segment;
    private int lastClass;
    private boolean unsorted;
    private boolean pending;
    private int base;
    private int here;
    private int mark;

    private NtsNormalize(int form, String source, int base) {
        this.form = form;
        this.source = source;
        this.base = base;
        this.units = new char[32];
        this.pending = true;
    }

    /**
     * The compatibility tables, which {@link NtsNormalizeCompat} supplies for
     * NFKC and NFKD so that this class never names them. Read through methods,
     * so the tables load with their first lookup rather than the first call.
     */
    abstract static class Compat {
        /** The compatibility value of {@code c}: 0, or its decomposition in {@link #pool}. */
        abstract int lookup(int c);

        abstract char[] pool();
    }

    /** {@code String.prototype.normalize("NFC")}. */
    public static String nfc(String s) {
        return normalize(s, NFC, null);
    }

    /** {@code String.prototype.normalize("NFD")}. */
    public static String nfd(String s) {
        return normalize(s, NFD, null);
    }

    /**
     * {@code s} in {@code form}; {@code s} itself when it already is. The
     * compatibility forms need {@code k}.
     */
    static String normalize(String s, int form, Compat k) {
        int span = span(s, form, k);
        if (span == s.length()) {
            return s;
        }
        return from(s, span, form, k);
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

    static int lookup(char[] top, char[] mid, char[] data, int c) {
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

    /** The combining class of {@code c}. */
    private static int classOf(int c) {
        int v = canonical(c);
        return v >= NtsNormalizeTables.MARK ? (v & 0xFF) : 0;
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
    private static int check(int c, int form, Compat k) {
        if (hangul(c)) {
            return composes(form) ? 0 : -1;
        }
        if (form >= NFKC && k.lookup(c) != 0) {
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
    private static int span(String s, int form, Compat k) {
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
            int cls = check(c, form, k);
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

    private void write(int c) {
        if (length + 2 > units.length) {
            units = java.util.Arrays.copyOf(units, Math.max(units.length * 2, length + 2));
        }
        if (c >= 0x10000) {
            units[length++] = (char) (0xD800 + ((c - 0x10000) >>> 10));
            units[length++] = (char) (0xDC00 + ((c - 0x10000) & 0x3FF));
        } else {
            units[length++] = (char) c;
        }
    }

    /**
     * Put the run [run, length) in canonical order: stably by class, insertion
     * for a short run and counting for a long one, so the sort is linear in
     * the run's length.
     */
    private void sortRun() {
        unsorted = false;
        int start = run;
        int end = length;
        int[] entries = new int[end - start];
        int count = 0;
        for (int at = start; at < end;) {
            int c = units[at++];
            if (c >= 0xD800 && c < 0xDC00 && at < end && units[at] >= 0xDC00 && units[at] < 0xE000) {
                c = 0x10000 + ((c - 0xD800) << 10) + (units[at++] - 0xDC00);
            }
            entries[count++] = (c << 8) | classOf(c);
        }
        int[] sorted = entries;
        if (count <= 32) {
            for (int i = 1; i < count; i++) {
                int entry = entries[i];
                int j = i;
                while (j > 0 && (entries[j - 1] & 0xFF) > (entry & 0xFF)) {
                    entries[j] = entries[j - 1];
                    j--;
                }
                entries[j] = entry;
            }
        } else {
            int[] first = new int[257];
            for (int i = 0; i < count; i++) {
                first[(entries[i] & 0xFF) + 1]++;
            }
            for (int k = 1; k < 257; k++) {
                first[k] += first[k - 1];
            }
            sorted = new int[count];
            for (int i = 0; i < count; i++) {
                sorted[first[entries[i] & 0xFF]++] = entries[i];
            }
        }
        int at = start;
        for (int i = 0; i < count; i++) {
            int c = sorted[i] >>> 8;
            if (c >= 0x10000) {
                units[at++] = (char) (0xD800 + ((c - 0x10000) >>> 10));
                units[at++] = (char) (0xDC00 + ((c - 0x10000) & 0x3FF));
            } else {
                units[at++] = (char) c;
            }
        }
    }

    private void closeRun() {
        if (unsorted) {
            sortRun();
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

    /**
     * Compose the segment [segment, length) in place, in canonical order
     * already: each code point combines with the last starter unless a code
     * point between them blocks it. The write position never passes the read
     * position, so the segment is rewritten where it stands.
     */
    private void compose() {
        char[] u = units;
        int end = length;
        int read = segment;
        int write = segment;
        // `starter` is a unit index, or `end` for none; 256 marks a segment
        // that opens with a non-starter as blocked.
        int starter = end;
        int starterCode = 0;
        int last = 256;
        while (read < end) {
            int c = u[read++];
            if (c >= 0xD800 && c < 0xDC00 && read < end && u[read] >= 0xDC00 && u[read] < 0xE000) {
                c = 0x10000 + ((c - 0xD800) << 10) + (u[read++] - 0xDC00);
            }
            int cls = classOf(c);
            if (starter != end && (last < cls || last == 0)) {
                int composite = composePair(starterCode, c);
                if (composite != 0) {
                    int was = starterCode >= 0x10000 ? 2 : 1;
                    int now = composite >= 0x10000 ? 2 : 1;
                    if (now != was) {
                        System.arraycopy(u, starter + was, u, starter + now, write - starter - was);
                        write = write + now - was;
                    }
                    if (now == 2) {
                        u[starter] = (char) (0xD800 + ((composite - 0x10000) >>> 10));
                        u[starter + 1] = (char) (0xDC00 + ((composite - 0x10000) & 0x3FF));
                    } else {
                        u[starter] = (char) composite;
                    }
                    starterCode = composite;
                    continue;
                }
            }
            if (cls == 0) {
                starter = write;
                starterCode = c;
            }
            last = cls;
            if (c >= 0x10000) {
                u[write++] = (char) (0xD800 + ((c - 0x10000) >>> 10));
                u[write++] = (char) (0xDC00 + ((c - 0x10000) & 0x3FF));
            } else {
                u[write++] = (char) c;
            }
        }
        length = write;
    }

    /**
     * Make the output real: the input before {@code base}, then what the
     * output holds, with room for the rest of the input.
     */
    private void materialize() {
        char[] real = new char[Math.max(source.length() + 16, base + length + 16)];
        System.arraycopy(units, 0, real, base, length);
        source.getChars(0, base, real, 0);
        units = real;
        length += base;
        run += base;
        segment += base;
        pending = false;
    }

    /**
     * While pending, the segment just composed is the output: drop it when it
     * is the input it came from, [base, here), and make the output real when
     * it is not.
     */
    private void settle() {
        boolean same = length == here - base;
        for (int at = 0; same && at < length; at++) {
            same = units[at] == source.charAt(base + at);
        }
        if (!same) {
            materialize();
            return;
        }
        base = here;
        length = 0;
        run = 0;
    }

    /**
     * A starter is about to begin a new segment: finish the one before it. A
     * boundary inside a code point's decomposition splits that code point, so
     * the output differs there.
     */
    private void openSegment() {
        if (pending && length != mark) {
            materialize();
        }
        closeRun();
        if (length - segment > 1) {
            compose();
        }
        if (pending) {
            settle();
        }
        segment = length;
    }

    /** Write a starter (class 0) and start a new run after it. */
    private void starter(int c) {
        closeRun();
        write(c);
        run = length;
        lastClass = 0;
    }

    /** Write one fully decomposed code point whose canonical value is {@code v}. */
    private void emit(int c, int v) {
        if (v >= NtsNormalizeTables.MARK && (v & 0xFF) != 0) {
            int cls = v & 0xFF;
            if (cls < lastClass) {
                unsorted = true;
            } else {
                lastClass = cls;
            }
            write(c);
            return;
        }
        if (composes(form) && boundary(v)) {
            openSegment();
        }
        starter(c);
    }

    /** Write a pool entry's UTF-16 units, each code point by its value. */
    private void emitUnits(char[] pool, int start, int count) {
        for (int i = 0; i < count; i++) {
            int c = pool[start + i];
            if (c >= 0xD800 && c < 0xDC00 && i + 1 < count) {
                c = 0x10000 + ((c - 0xD800) << 10) + (pool[start + i + 1] - 0xDC00);
                i++;
            }
            emit(c, canonical(c));
        }
    }

    /**
     * Whether the code point at {@code at} is a starter nothing before it
     * composes with or reorders across, under any form: then a primary
     * composite before it is already composed and needs no decomposing. The
     * end of the string is one.
     */
    private static boolean closes(String s, int at, int form, Compat k) {
        if (at >= s.length()) {
            return true;
        }
        int c = s.codePointAt(at);
        if (form >= NFKC && c >= NtsNormalizeTables.MIN_NFKC && !hangul(c) && k.lookup(c) != 0) {
            return false;
        }
        if (c < NtsNormalizeTables.MIN_NFD || hangul(c)) {
            return true;
        }
        int v = canonical(c);
        return v < NtsNormalizeTables.MIN_MAYBE
            || (v >= NtsNormalizeTables.MIN_NFC_YES && v < NtsNormalizeTables.MIN_NFC_NO);
    }

    /**
     * Normalize from the first unit that may change ({@code span}). The
     * composing forms start pending: a quick-check "maybe" that composes back
     * to itself, as {@code q} and U+0301 do, answers the input without a copy.
     * The decomposing forms' quick check stops only where the text changes, so
     * their output is real from the start.
     */
    private static String from(String s, int span, int form, Compat k) {
        int length = s.length();
        int start = span;
        while (start > 0) {
            start = back(s, start);
            int c = s.codePointAt(start);
            if (hangul(c) || boundary(canonical(c))) {
                break;
            }
        }
        NtsNormalize out = new NtsNormalize(form, s, start);
        boolean composes = composes(form);
        if (!composes) {
            out.materialize();
        }
        int floor = floor(form);
        // Below both the form's floor and the first decomposable code point.
        int copy = Math.min(floor, NtsNormalizeTables.MIN_NFD);
        int at = start;
        while (at < length) {
            out.here = at;
            out.mark = out.length;
            int c = s.codePointAt(at);
            at += Character.charCount(c);
            if (c < copy) {
                if (composes) {
                    out.openSegment();
                }
                out.starter(c);
                continue;
            }
            if (hangul(c)) {
                if (composes && closes(s, at, form, k)) {
                    out.openSegment();
                    out.starter(c);
                    continue;
                }
                int index = c - HANGUL_S;
                int l = HANGUL_L + index / HANGUL_N_COUNT;
                int v = HANGUL_V + (index % HANGUL_N_COUNT) / HANGUL_T_COUNT;
                out.emit(l, canonical(l));
                out.emit(v, canonical(v));
                if (index % HANGUL_T_COUNT != 0) {
                    int t = HANGUL_T + index % HANGUL_T_COUNT;
                    out.emit(t, canonical(t));
                }
                continue;
            }
            if (form >= NFKC) {
                int entry = k.lookup(c);
                if (entry != 0) {
                    char[] pool = k.pool();
                    out.emitUnits(pool, entry + 1, pool[entry]);
                    continue;
                }
            }
            int v = canonical(c);
            if (v >= NtsNormalizeTables.MIN_DECOMPOSITION && v < NtsNormalizeTables.MARK) {
                if (composes && v >= NtsNormalizeTables.MIN_NFC_YES && v < NtsNormalizeTables.MIN_NFC_NO
                        && closes(s, at, form, k)) {
                    out.openSegment();
                    out.starter(c);
                    continue;
                }
                char[] pool = NtsNormalizeTables.CANONICAL_POOL;
                out.emitUnits(pool, v + 1, pool[v] & NtsNormalizeTables.LENGTH_MASK);
                continue;
            }
            out.emit(c, v);
        }
        out.here = length;
        out.mark = out.length;
        if (composes) {
            out.openSegment();
        } else {
            out.closeRun();
        }
        return out.pending ? s : new String(out.units, 0, out.length);
    }
}
