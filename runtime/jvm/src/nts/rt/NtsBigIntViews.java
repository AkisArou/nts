package nts.rt;

/** Packed operations selected only for BigInt64Array or BigUint64Array. */
public final class NtsBigIntViews {
    private NtsBigIntViews() {}

    public static boolean isKind(NtsValue value, double kind) {
        Object ref = value == null ? null : value.ref;
        return kind == 9.0 ? ref instanceof NtsViewI64 : ref instanceof NtsViewU64;
    }

    public static long getBits(NtsView view, int index) {
        return NtsView.read64(view.buffer.bytes, NtsView.atInt(view, index));
    }

    public static long getProvedBits(NtsView view, int index) {
        return NtsView.read64(view.buffer.bytes, view.offset + (index << 3));
    }

    public static NtsBigInt getSignedProved(NtsView view, int index) {
        return NtsBigInt.fromLong(getProvedBits(view, index));
    }

    public static NtsBigInt getUnsignedProved(NtsView view, int index) {
        return NtsBigInt.of(0L, getProvedBits(view, index));
    }

    public static void setBits(NtsView view, int index, long bits) {
        NtsView.write64(view.buffer.bytes, NtsView.atInt(view, index), bits);
    }

    public static void setProvedBits(NtsView view, int index, long bits) {
        NtsView.write64(view.buffer.bytes, view.offset + (index << 3), bits);
    }

    public static void setProved(NtsView view, int index, NtsBigInt value) {
        setProvedBits(view, index, value.lo);
    }

    public static long lowBits(NtsBigInt value) {
        return value.lo;
    }

    public static NtsBigInt fromUnsignedLong(long value) {
        return NtsBigInt.of(0L, value);
    }

    public static NtsValue element(NtsView view, double index) {
        if (!hasBigIntIndex(view, index)) {
            return NtsValue.UNDEFINED_VALUE;
        }
        return view.erasedElement((int) index);
    }

    /** The bigint view kinds have identical low bits, including across a signed/unsigned copy. */
    public static void copyBigInt(NtsView target, NtsView source, double offset) {
        int count = NtsView.elements(source);
        if (count != 0) {
            System.arraycopy(source.buffer.bytes, source.offset,
                target.buffer.bytes, target.offset + ((int) offset << 3), count << 3);
        }
    }

    /** Fill a bigint view with the already truncated 64-bit slot value. */
    public static void fillBigInt(NtsView view, long bits, double from, double to) {
        int length = NtsView.elements(view);
        int start = NtsView.relative(from, length);
        int end = NtsView.relative(to, length);
        byte[] bytes = view.buffer.bytes;
        for (int i = start; i < end; i++) {
            NtsView.write64(bytes, view.offset + (i << 3), bits);
        }
    }

    static boolean hasBigIntIndex(NtsView view, double index) {
        return index >= 0 && index < NtsView.elements(view) && (int) index == index;
    }

    public static String toText(NtsView view) {
        return joinBounded(view, ",", 536870888);
    }

    public static String joinBounded(NtsView view, String separator, int limit) {
        boolean signed = view instanceof NtsViewI64;
        int length = NtsView.elements(view);
        if (length == 0) {
            return "";
        }
        long separators = (long) (length - 1) * separator.length();
        if (separators + length > limit) {
            return null;
        }
        StringBuilder out = new StringBuilder(NtsArrays.joinCapacity(length, separator, 8));
        for (int i = 0; i < length; i++) {
            long bits = NtsView.read64(view.buffer.bytes, view.offset + (i << 3));
            if (i != 0) {
                out.append(separator);
            }
            if (signed || bits >= 0) {
                out.append(bits);
            } else {
                out.append(Long.toUnsignedString(bits));
            }
            if (out.length() > limit) {
                return null;
            }
        }
        return out.toString();
    }

}
