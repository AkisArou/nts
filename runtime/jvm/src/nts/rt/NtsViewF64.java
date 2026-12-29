package nts.rt;

/** `Float64Array`: 8-byte elements over an {@link NtsBuffer}. */
public class NtsViewF64 extends NtsView {
    protected NtsViewF64(NtsBuffer buffer, int offset, int declared) { super(buffer, offset, declared, 3); }

    /** The runtime helper's original arguments, validated without allocating
     * an intermediate view. Generated subclasses delegate this constructor. */
    protected NtsViewF64(NtsBuffer buffer, double byteOffset, double length,
                        double kind, boolean tracking) {
        this(buffer, NtsBuffer.toIndex(byteOffset, "byteOffset"),
            tracking ? -1 : NtsBuffer.toIndex(length, "length"));
        check(buffer, this.offset, this.declared, 8);
    }

    /** The view {@code subarray} and {@code slice} make: of this view's own
     * class, which a class extending a typed array overrides to make its own
     * (JavaScript's species). */
    protected NtsViewF64 like(NtsBuffer buffer, int offset, int declared) {
        return new NtsViewF64(buffer, offset, declared);
    }

    /** Tracks the buffer's length. */
    public static NtsViewF64 over(NtsBuffer buffer, double byteOffset) {
        return new NtsViewF64(buffer, byteOffset, 0, 0, true);
    }

    /** A fixed number of elements. */
    public static NtsViewF64 part(NtsBuffer buffer, double byteOffset, double length) {
        return new NtsViewF64(buffer, byteOffset, length, 0, false);
    }

    /** `new Float64Array(n)`: its own buffer, zero filled. */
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
    public static NtsViewF64 create(NtsBuffer buffer, double byteOffset, double length,
                            double kind, boolean tracking) {
        return new NtsViewF64(buffer, byteOffset, length, kind, tracking);
    }

    public static NtsViewF64 of(double length) {
        int n = NtsBuffer.toIndex(length, "length");
        return new NtsViewF64(NtsBuffer.allocate((double) n * 8), 0, n);
    }

    public static double get(NtsViewF64 view, double index) {
        int a = at(view, index);
        return load(view.buffer.bytes, a);
    }

    public static void set(NtsViewF64 view, double index, double v) {
        int a = at(view, index);
        store(view.buffer.bytes, a, v);
    }

    /** The index already an `int`; see {@link NtsView#atInt}. */
    public static double getAt(NtsViewF64 view, int index) {
        int a = atInt(view, index);
        return load(view.buffer.bytes, a);
    }

    /** The index already an `int`; see {@link NtsView#atInt}. */
    public static void setAt(NtsViewF64 view, int index, double v) {
        int a = atInt(view, index);
        store(view.buffer.bytes, a, v);
    }

    /** A read the middle end proved in range; see {@link NtsView#atProved}. */
    public static double getProved(NtsViewF64 view, int index) {
        return load(view.buffer.bytes, atProved(view, index));
    }

    /** A store the middle end proved in range; see {@link NtsView#atProved}. */
    public static void setProved(NtsViewF64 view, int index, double value) {
        store(view.buffer.bytes, atProved(view, index), value);
    }

    /** The element at byte `a`: every read goes through here. */
    private static double load(byte[] b, int a) {
        return Double.longBitsToDouble(read64(b, a));
    }

    /** And every store. */
    private static void store(byte[] b, int a, double value) {
        write64(b, a, Double.doubleToRawLongBits(value));
    }

    /** A view of the same buffer, not a copy. */
    public static NtsViewF64 subarray(NtsViewF64 view, double begin, double end) {
        int n = count(view);
        int from = relative(begin, n);
        int to = relative(end, n);
        return view.like(view.buffer, view.offset + from * 8, Math.max(0, to - from));
    }

    /** {@code count} elements of zero, in a buffer of their own and of
     * {@code view}'s class: what `map` and `filter` fill. */
    public static NtsViewF64 blank(NtsViewF64 view, double count) {
        return view.like(NtsBuffer.allocate(count * 8), 0, (int) count);
    }

    /** A copy, in a buffer of its own. */
    public static NtsViewF64 slice(NtsViewF64 view, double begin, double end) {
        int n = count(view);
        int from = relative(begin, n);
        int to = relative(end, n);
        int taken = Math.max(0, to - from);
        NtsViewF64 out = view.like(NtsBuffer.allocate((double) taken * 8), 0, taken);
        System.arraycopy(view.buffer.bytes, view.offset + from * 8,
            out.buffer.bytes, 0, taken * 8);
        return out;
    }

    public static void fill(NtsViewF64 view, double v, double begin, double end) {
        int n = count(view);
        int from = relative(begin, n);
        int to = relative(end, n);
        for (int i = from; i < to; i++) { set(view, i, v); }
    }

    @Override double readAt(int index) { return getAt(this, index); }

    @Override void sortElements(int count) {
        byte[] b = buffer.bytes;
        double[] elements = new double[count];
        int numeric = 0;
        int nan = 0;
        for (int i = 0, a = offset; i < count; i++, a += 8) {
            double value = load(b, a);
            if (Double.isNaN(value)) {
                System.arraycopy(b, a, b, offset + nan++ * 8, 8);
            } else {
                elements[numeric++] = value;
            }
        }
        // Move the original NaN bits to the end before writing the numbers.
        System.arraycopy(b, offset, b, offset + numeric * 8, nan * 8);
        java.util.Arrays.sort(elements, 0, numeric);
        for (int i = 0, a = offset; i < numeric; i++, a += 8) { store(b, a, elements[i]); }
    }

    @Override void writeAt(int index, double value) { setAt(this, index, value); }

    /**
     * A Java {@code double[]} copied into a view of its own.
     *
     * <p><strong>A copy, and it has to be.</strong> A view is a window onto an
     * {@link NtsBuffer}, which is {@code byte[]}-backed so that two views of
     * different widths can share one buffer and {@code subarray} can alias.
     * A Java {@code double[]} is none of those things -- it has no buffer, no
     * byte offset, and nothing to alias against -- so there is no store to
     * adopt, only elements to move.
     *
     * <p>Measured before being accepted: a bulk copy of this shape runs at
     * 0.04 ns per element, far below the call that produced the array. The
     * loop below is the simple form; if a profile ever asks, the bulk path is
     * {@code ByteBuffer.asIntBuffer().put} and its equivalents.
     */
    public static NtsViewF64 from(double[] xs) {
        if (xs == null) { return of(0); }
        NtsViewF64 view = of(xs.length);
        for (int i = 0; i < xs.length; i++) { setAt(view, i, xs[i]); }
        return view;
    }
}
