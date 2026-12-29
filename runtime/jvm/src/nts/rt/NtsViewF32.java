package nts.rt;

/** `Float32Array`: 4-byte elements over an {@link NtsBuffer}.
 *
 * <p>`floatToRawIntBits`, so a NaN keeps its payload -- `floatToIntBits` canonicalises and node does not. Measured; see `memory.rs`. */
public class NtsViewF32 extends NtsView {
    protected NtsViewF32(NtsBuffer buffer, int offset, int declared) { super(buffer, offset, declared, 2); }

    /** The runtime helper's original arguments, validated without allocating
     * an intermediate view. Generated subclasses delegate this constructor. */
    protected NtsViewF32(NtsBuffer buffer, double byteOffset, double length,
                        double kind, boolean tracking) {
        this(buffer, NtsBuffer.toIndex(byteOffset, "byteOffset"),
            tracking ? -1 : NtsBuffer.toIndex(length, "length"));
        check(buffer, this.offset, this.declared, 4);
    }

    /** The view {@code subarray} and {@code slice} make: of this view's own
     * class, which a class extending a typed array overrides to make its own
     * (JavaScript's species). */
    protected NtsViewF32 like(NtsBuffer buffer, int offset, int declared) {
        return new NtsViewF32(buffer, offset, declared);
    }

    /** Tracks the buffer's length. */
    public static NtsViewF32 over(NtsBuffer buffer, double byteOffset) {
        return new NtsViewF32(buffer, byteOffset, 0, 0, true);
    }

    /** A fixed number of elements. */
    public static NtsViewF32 part(NtsBuffer buffer, double byteOffset, double length) {
        return new NtsViewF32(buffer, byteOffset, length, 0, false);
    }

    /** `new Float32Array(n)`: its own buffer, zero filled. */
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
    public static NtsViewF32 create(NtsBuffer buffer, double byteOffset, double length,
                            double kind, boolean tracking) {
        return new NtsViewF32(buffer, byteOffset, length, kind, tracking);
    }

    public static NtsViewF32 of(double length) {
        int n = NtsBuffer.toIndex(length, "length");
        return new NtsViewF32(NtsBuffer.allocate((double) n * 4), 0, n);
    }

    public static double get(NtsViewF32 view, double index) {
        int a = at(view, index);
        return load(view.buffer.bytes, a);
    }

    public static void set(NtsViewF32 view, double index, double v) {
        int a = at(view, index);
        store(view.buffer.bytes, a, (float) v);
    }

    /** The index already an `int`; see {@link NtsView#atInt}. */
    public static double getAt(NtsViewF32 view, int index) {
        return getFloat(view, index);
    }

    /** The index already an `int`; see {@link NtsView#atInt}. */
    public static void setAt(NtsViewF32 view, int index, double v) {
        setFloat(view, index, (float) v);
    }

    /**
     * The element as an `F`, which is what `Float{32}` is here: the `float`
     * the bytes hold, which `getAt` widens.
     */
    public static float getFloat(NtsViewF32 view, int index) {
        int a = atInt(view, index);
        return load(view.buffer.bytes, a);
    }

    public static void setFloat(NtsViewF32 view, int index, float value) {
        int a = atInt(view, index);
        store(view.buffer.bytes, a, value);
    }

    /** A read the middle end proved in range; see {@link NtsView#atProved}. */
    public static float getProved(NtsViewF32 view, int index) {
        return load(view.buffer.bytes, atProved(view, index));
    }

    /** A store the middle end proved in range; see {@link NtsView#atProved}. */
    public static void setProved(NtsViewF32 view, int index, float value) {
        store(view.buffer.bytes, atProved(view, index), value);
    }

    /** The element at byte `a`: every read goes through here. */
    private static float load(byte[] b, int a) {
        return Float.intBitsToFloat((b[a] & 0xFF) | ((b[a + 1] & 0xFF) << 8) | ((b[a + 2] & 0xFF) << 16) | (b[a + 3] << 24));
    }

    /** And every store. */
    private static void store(byte[] b, int a, float value) {
        int x = Float.floatToRawIntBits(value); b[a] = (byte) x; b[a + 1] = (byte) (x >> 8); b[a + 2] = (byte) (x >> 16); b[a + 3] = (byte) (x >> 24);
    }

    /** A view of the same buffer, not a copy. */
    public static NtsViewF32 subarray(NtsViewF32 view, double begin, double end) {
        int n = count(view);
        int from = relative(begin, n);
        int to = relative(end, n);
        return view.like(view.buffer, view.offset + from * 4, Math.max(0, to - from));
    }

    /** {@code count} elements of zero, in a buffer of their own and of
     * {@code view}'s class: what `map` and `filter` fill. */
    public static NtsViewF32 blank(NtsViewF32 view, double count) {
        return view.like(NtsBuffer.allocate(count * 4), 0, (int) count);
    }

    /** A copy, in a buffer of its own. */
    public static NtsViewF32 slice(NtsViewF32 view, double begin, double end) {
        int n = count(view);
        int from = relative(begin, n);
        int to = relative(end, n);
        int taken = Math.max(0, to - from);
        NtsViewF32 out = view.like(NtsBuffer.allocate((double) taken * 4), 0, taken);
        System.arraycopy(view.buffer.bytes, view.offset + from * 4,
            out.buffer.bytes, 0, taken * 4);
        return out;
    }

    public static void fill(NtsViewF32 view, double v, double begin, double end) {
        int n = count(view);
        int from = relative(begin, n);
        int to = relative(end, n);
        for (int i = from; i < to; i++) { set(view, i, v); }
    }

    @Override double readAt(int index) { return getAt(this, index); }

    @Override void sortElements(int count) {
        byte[] b = buffer.bytes;
        float[] elements = new float[count];
        int numeric = 0;
        int nan = 0;
        for (int i = 0, a = offset; i < count; i++, a += 4) {
            float value = load(b, a);
            if (Float.isNaN(value)) {
                System.arraycopy(b, a, b, offset + nan++ * 4, 4);
            } else {
                elements[numeric++] = value;
            }
        }
        // Move the original NaN bits to the end before writing the numbers.
        System.arraycopy(b, offset, b, offset + numeric * 4, nan * 4);
        java.util.Arrays.sort(elements, 0, numeric);
        for (int i = 0, a = offset; i < numeric; i++, a += 4) { store(b, a, elements[i]); }
    }

    @Override void writeAt(int index, double value) { setAt(this, index, value); }

    /**
     * A Java {@code float[]} copied into a view of its own.
     *
     * <p><strong>A copy, and it has to be.</strong> A view is a window onto an
     * {@link NtsBuffer}, which is {@code byte[]}-backed so that two views of
     * different widths can share one buffer and {@code subarray} can alias.
     * A Java {@code float[]} is none of those things -- it has no buffer, no
     * byte offset, and nothing to alias against -- so there is no store to
     * adopt, only elements to move.
     *
     * <p>Measured before being accepted: a bulk copy of this shape runs at
     * 0.04 ns per element, far below the call that produced the array. The
     * loop below is the simple form; if a profile ever asks, the bulk path is
     * {@code ByteBuffer.asIntBuffer().put} and its equivalents.
     */
    public static NtsViewF32 from(float[] xs) {
        if (xs == null) { return of(0); }
        NtsViewF32 view = of(xs.length);
        for (int i = 0; i < xs.length; i++) { setAt(view, i, xs[i]); }
        return view;
    }
}
