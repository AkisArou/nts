package nts.rt;

/**
 * `BigUint64Array`: 8-byte elements over an {@link NtsBuffer}, as {@link NtsBigInt}.
 *
 * <p>The only views whose element is not a `double`. A bigint is 128 bits in
 * this runtime and the element is 64, so a read zero-fills the high word and a write keeps the low one.
 *
 * <p>Little-endian, because a typed array is platform order and every platform
 * this runs on is little-endian. `DataView` is where the choice lives.
 */
public class NtsViewU64 extends NtsView {
    protected NtsViewU64(NtsBuffer buffer, int offset, int declared) { super(buffer, offset, declared, 3); }

    /** The runtime helper's original arguments, validated without allocating
     * an intermediate view. Generated subclasses delegate this constructor. */
    protected NtsViewU64(NtsBuffer buffer, double byteOffset, double length,
                        double kind, boolean tracking) {
        this(buffer, NtsBuffer.toIndex(byteOffset, "byteOffset"),
            tracking ? -1 : NtsBuffer.toIndex(length, "length"));
        check(buffer, this.offset, this.declared, 8);
    }

    /** The view {@code subarray} and {@code slice} make: of this view's own
     * class, which a class extending a typed array overrides to make its own
     * (JavaScript's species). */
    protected NtsViewU64 like(NtsBuffer buffer, int offset, int declared) {
        return new NtsViewU64(buffer, offset, declared);
    }

    /** Tracks the buffer's length. */
    public static NtsViewU64 over(NtsBuffer buffer, double byteOffset) {
        return new NtsViewU64(buffer, byteOffset, 0, 0, true);
    }

    /** A fixed number of elements. */
    public static NtsViewU64 part(NtsBuffer buffer, double byteOffset, double length) {
        return new NtsViewU64(buffer, byteOffset, length, 0, false);
    }

    /** `new BigUint64Array(n)`: its own buffer, zero filled. */
    /**
     * The lowering's constructor, as `nts_view_new` spells it.
     *
     * <p>A transliteration of the C signature, `kind` and all -- and `kind` is
     * unused here, deliberately. That struct carries a kind because it is one
     * type for nine element widths; this runtime has eleven classes, so the
     * class *is* the kind and the argument is already answered by the method
     * being called at all. Record 0182 is why it is eleven classes: 0.177
     * ns/element through a monomorphic accessor against 0.924 through one that
     * switches.
     *
     * <p>It stays in the signature because the repository's rule for runtime
     * helpers is that the Java transliterates the C header, `double` parameters
     * and all, so that `hir::runtime` remains the single answer about what a
     * helper takes. Dropping it would make this the one helper whose arity a
     * backend decided for itself, and the extern table would need argument
     * surgery no other entry performs.
     */
    public static NtsViewU64 create(NtsBuffer buffer, double byteOffset, double length,
                            double kind, boolean tracking) {
        return new NtsViewU64(buffer, byteOffset, length, kind, tracking);
    }

    public static NtsViewU64 of(double length) {
        int n = NtsBuffer.toIndex(length, "length");
        return new NtsViewU64(NtsBuffer.allocate((double) n * 8), 0, n);
    }

    public static NtsBigInt get(NtsViewU64 view, double index) {
        return unsigned(read64(view.buffer.bytes, at(view, index)));
    }

    /** Zero in the high word, so the top bit is a value and not a sign. */
    private static NtsBigInt unsigned(long low) { return NtsBigInt.of(0L, low); }

    /** The index already an `int`; see {@link NtsView#atInt}. */
    public static NtsBigInt getAt(NtsViewU64 view, int index) {
        return unsigned(read64(view.buffer.bytes, atInt(view, index)));
    }

    @Override NtsValue erasedElement(int index) {
        return NtsValue.ofBigInt(NtsBigIntViews.getUnsignedProved(this, index));
    }

    @Override String joinErased(String separator, int limit) {
        return NtsBigIntViews.joinBounded(this, separator, limit);
    }

    /**
     * The low 64 bits, which is `BigInt.asIntN(64, v)` for the signed view and
     * `asUintN` for the unsigned one -- and the same bits either way, so the
     * two stores are identical and only the reads differ.
     */
    public static void set(NtsViewU64 view, double index, NtsBigInt v) {
        write64(view.buffer.bytes, at(view, index), v.lo);
    }

    /** The index already an `int`; see {@link NtsView#atInt}. */
    public static void setAt(NtsViewU64 view, int index, NtsBigInt v) {
        write64(view.buffer.bytes, atInt(view, index), v.lo);
    }

    /** A view of the same buffer, not a copy. */
    public static NtsViewU64 subarray(NtsViewU64 view, double begin, double end) {
        int n = count(view);
        int from = relative(begin, n);
        int to = relative(end, n);
        return view.like(view.buffer, view.offset + (from << 3), Math.max(0, to - from));
    }

    /** {@code count} elements of zero, in a buffer of their own and of
     * {@code view}'s class: what `map` and `filter` fill. */
    public static NtsViewU64 blank(NtsViewU64 view, double count) {
        return view.like(NtsBuffer.allocate(count * 8), 0, (int) count);
    }

    /** A copy, in a buffer of its own. */
    public static NtsViewU64 slice(NtsViewU64 view, double begin, double end) {
        int n = count(view);
        int from = relative(begin, n);
        int to = relative(end, n);
        int taken = Math.max(0, to - from);
        NtsViewU64 out = view.like(NtsBuffer.allocate((double) taken * 8), 0, taken);
        System.arraycopy(view.buffer.bytes, view.offset + (from << 3),
            out.buffer.bytes, 0, taken << 3);
        return out;
    }

    public static void fill(NtsViewU64 view, NtsBigInt v, double begin, double end) {
        int n = count(view);
        int from = relative(begin, n);
        int to = relative(end, n);
        for (int i = from; i < to; i++) { setAt(view, i, v); }
    }

    /**
     * A bigint element is not a `double`, and mixing is a `TypeError` in the
     * language rather than a conversion -- *"Cannot mix BigInt and other
     * types"*. So the generic bulk operations refuse here rather than lose the
     * top bits silently, and the bigint views have their own {@link #set} and
     * inherit `copyWithin`, which moves bytes and does not care what they mean.
     */
    @Override double readAt(int index) {
        throw new NtsRefusal("a TypeError: cannot mix BigInt and other types");
    }

    /** Java's `long` is signed, so the sign bit is flipped around the sort. */
    @Override void sortElements(int count) {
        byte[] b = buffer.bytes;
        long[] elements = new long[count];
        for (int i = 0, a = offset; i < count; i++, a += 8) { elements[i] = read64(b, a) ^ Long.MIN_VALUE; }
        java.util.Arrays.sort(elements);
        for (int i = 0, a = offset; i < count; i++, a += 8) { write64(b, a, elements[i] ^ Long.MIN_VALUE); }
    }

    @Override void writeAt(int index, double value) {
        throw new NtsRefusal("a TypeError: cannot mix BigInt and other types");
    }

    /** Elementwise, and the same-buffer case reads from a snapshot. */
    public static void set(NtsViewU64 view, NtsViewU64 source, double offset) {
        NtsBuffer.alive(view.buffer);
        NtsBuffer.alive(source.buffer);
        int at = NtsBuffer.toIndex(offset, "offset");
        int taken = count(source);
        if (at + (long) taken > count(view)) {
            throw new NtsRefusal("a RangeError: " + taken + " elements at " + at
                + " is past the end of a " + count(view) + " element view");
        }
        long[] snapshot = new long[taken];
        for (int i = 0; i < taken; i++) { snapshot[i] = read64(source.buffer.bytes, atInt(source, i)); }
        for (int i = 0; i < taken; i++) { write64(view.buffer.bytes, atInt(view, at + i), snapshot[i]); }
    }
}
