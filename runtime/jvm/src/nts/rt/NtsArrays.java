package nts.rt;

/** Element-independent operations; array storage stays primitive and specialized. */
final class NtsArrays {
    private NtsArrays() {}
    static final int MAX_ARRAY = Integer.MAX_VALUE - 8;
    private static final int MAX_GAP = 1 << 21;

    static double toInteger(double x) {
        if (Double.isNaN(x)) { return 0.0; }
        return x < 0.0 ? Math.ceil(x) : Math.floor(x);
    }

    // For an int-sized container, d2i saturation has exactly the required bounds
    // behavior. Truncate BEFORE applying a relative offset: -0.5 becomes 0.
    /**
     * The slot a checked store into a growable array writes, which is C's
     * `nts_slot_or_grow` rule exactly: an integral index already in range, or
     * an integral index equal to `length` -- an append by one, the only growth.
     * Anything else refuses with the bounds refusal a read gives: past the end
     * (a hole has no representation in a dense array, and filling it with the
     * element's zero -- `0.0` in a `double[]` -- is a silent wrong answer),
     * negative, fractional or NaN (each a property write in JavaScript, never
     * an element). The three `set`s did `(int) at`, so `1.5` wrote slot 1,
     * `NaN` slot 0, a negative index threw a bare
     * `ArrayIndexOutOfBoundsException`, and `xs[length + 4]` grew four holes.
     * The caller appends when the answer is `length`.
     */
    static int writableSlot(double at, int length) {
        if (at >= 0 && at <= length && at == (double) (int) at) {
            return (int) at;
        }
        return (int) NtsRuntime.outOfRange(at, length);
    }

    /** A store that leaves a gap in dense storage has a bounded gap size. */
    static int sparseSlot(double at, int length) {
        if (!(at > length && at <= 4294967294.0 && at == Math.floor(at))) {
            return (int) NtsRuntime.outOfRange(at, length);
        }
        if (at >= MAX_ARRAY || at - length > MAX_GAP) {
            throw new NtsRefusal("array store at " + at + " leaves too many holes at length " + length);
        }
        return (int) at;
    }

    static int clamp(double index, int length) {
        int at = (int) index;
        if (at < 0) { at += length; }
        return at < 0 ? 0 : Math.min(at, length);
    }

    static int offset(double index, int length) {
        int at = (int) index;
        if (at < 0) { at += length; }
        return at < 0 || at >= length ? -1 : at;
    }

    static int checkedLength(long wanted) {
        if (wanted < 0 || wanted > MAX_ARRAY) {
            throw new OutOfMemoryError("array capacity exhausted");
        }
        return (int) wanted;
    }

    static int growCapacity(int current, int wanted) {
        checkedLength(wanted);
        return (int) Math.min(MAX_ARRAY, Math.max((long) wanted, Math.max(4L, (long) current * 2)));
    }

    static int joinCapacity(int count, String separator, int average) {
        long size = (long) count * average + (long) Math.max(0, count - 1)
            * (separator == null ? 4 : separator.length());
        return (int) Math.max(16L, Math.min(65536L, size));
    }

    static String joinText(Object[] items, int count, String separator, int limit) {
        long length = (long) Math.max(0, count - 1) * separator.length();
        for (int i = 0; i < count; i++) {
            if (items[i] != null) { length += ((String) items[i]).length(); }
        }
        if (length > limit) { return null; }
        StringBuilder out = new StringBuilder((int) length);
        for (int i = 0; i < count; i++) {
            if (i != 0) { out.append(separator); }
            if (items[i] != null) { out.append((String) items[i]); }
        }
        return out.toString();
    }

    // A bound on the UTF-16 length of every Number spelling.
    static final int NUMBER_TEXT_MAX_UNITS = 40;

    static boolean appendJoinedNumber(StringBuilder out, String separator, double value, int limit) {
        long prefix = (long) out.length() + separator.length();
        // Only format into a temporary when the bound cannot settle whether the part fits.
        if (prefix + NUMBER_TEXT_MAX_UNITS <= limit) {
            out.append(separator);
            NtsRuntime.appendNumber(out, value);
            return true;
        }
        String part = NtsRuntime.numberToString(value);
        if (prefix + part.length() > limit) { return false; }
        out.append(separator).append(part);
        return true;
    }

    /**
     * `indexOf` over erased elements: `===`, which reads the tag, so a boxed
     * number is found whichever box holds it.
     */
    static int indexOfValue(Object[] items, int length, NtsValue needle) {
        for (int i = 0; i < length; i++) {
            if (items[i] != null && NtsValue.strictEq((NtsValue) items[i], needle)) { return i; }
        }
        return -1;
    }

    static int lastIndexOfValue(Object[] items, int length, NtsValue needle) {
        for (int i = length - 1; i >= 0; i--) {
            if (items[i] != null && NtsValue.strictEq((NtsValue) items[i], needle)) { return i; }
        }
        return -1;
    }

    /**
     * `includes`, whose `SameValueZero` finds a NaN where `===` does not, and
     * which reads a hole as `undefined` where `indexOf` passes over it.
     */
    static boolean includesValue(Object[] items, int length, NtsValue needle) {
        boolean nan = needle.tag == NtsValue.NUMBER && needle.num != needle.num;
        for (int i = 0; i < length; i++) {
            NtsValue held = NtsValue.orUndefined((NtsValue) items[i]);
            if (nan ? held.tag == NtsValue.NUMBER && held.num != held.num
                    : NtsValue.strictEq(held, needle)) { return true; }
        }
        return false;
    }

    // A hole in an array of erased values is a slot nothing was stored in: the
    // null reference, which no erased value is. A stored `undefined` is the
    // object `UNDEFINED_VALUE`.
    static boolean holeAt(Object[] items, int length, double index) {
        return index >= length || items[(int) index] == null;
    }
    static double presentFrom(Object[] items, int length, double index, double step) {
        for (int i = (int) index, by = (int) step; i >= 0 && i < length; i += by) {
            if (items[i] != null) { return i; }
        }
        return length;
    }
    static void holeChecked(Object[] items, int length, double index) {
        if (holeAt(items, length, index)) {
            throw new NtsRefusal("no element at " + (int) index
                + ", which this operation has no answer for");
        }
    }
    static void dense(Object[] items, int length) {
        for (int i = 0; i < length; i++) { holeChecked(items, length, i); }
    }
    static void holesFilled(Object[] items, int length) {
        for (int i = 0; i < length; i++) {
            if (items[i] == null) { items[i] = NtsValue.UNDEFINED_VALUE; }
        }
    }
    static boolean hasIndex(Object[] items, int length, double index) {
        int i = (int) index;
        return i == index && i >= 0 && i < length && items[i] != null;
    }
}
