package nts.rt;

/** `Uint32Array`: 4-byte elements over an {@link NtsBuffer}.
 *
 * <p>`long` in the read so the top bit is a value rather than a sign; the store is the signed one, because `ToInt32` and `ToUint32` write identical bits. */
public class NtsViewU32 extends NtsView {
    protected NtsViewU32(NtsBuffer buffer, int offset, int declared) { super(buffer, offset, declared, 2); }

    /** The runtime helper's original arguments, validated without allocating
     * an intermediate view. Generated subclasses delegate this constructor. */
    protected NtsViewU32(NtsBuffer buffer, double byteOffset, double length,
                        double kind, boolean tracking) {
        this(buffer, NtsBuffer.toIndex(byteOffset, "byteOffset"),
            tracking ? -1 : NtsBuffer.toIndex(length, "length"));
        check(buffer, this.offset, this.declared, 4);
    }

    /** The view {@code subarray} and {@code slice} make: of this view's own
     * class, which a class extending a typed array overrides to make its own
     * (JavaScript's species). */
    protected NtsViewU32 like(NtsBuffer buffer, int offset, int declared) {
        return new NtsViewU32(buffer, offset, declared);
    }

    /** Tracks the buffer's length. */
    public static NtsViewU32 over(NtsBuffer buffer, double byteOffset) {
        return new NtsViewU32(buffer, byteOffset, 0, 0, true);
    }

    /** A fixed number of elements. */
    public static NtsViewU32 part(NtsBuffer buffer, double byteOffset, double length) {
        return new NtsViewU32(buffer, byteOffset, length, 0, false);
    }

    /** `new Uint32Array(n)`: its own buffer, zero filled. */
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
    public static NtsViewU32 create(NtsBuffer buffer, double byteOffset, double length,
                            double kind, boolean tracking) {
        return new NtsViewU32(buffer, byteOffset, length, kind, tracking);
    }

    public static NtsViewU32 of(double length) {
        int n = NtsBuffer.toIndex(length, "length");
        return new NtsViewU32(NtsBuffer.allocate((double) n * 4), 0, n);
    }

    public static double get(NtsViewU32 view, double index) {
        int a = at(view, index);
        return load(view.buffer.bytes, a) & 0xFFFFFFFFL;
    }

    public static void set(NtsViewU32 view, double index, double v) {
        int a = at(view, index);
        store(view.buffer.bytes, a, NtsRuntime.toInt32(v));
    }

    /** The index already an `int`; see {@link NtsView#atInt}. */
    public static double getAt(NtsViewU32 view, int index) {
        return getInt(view, index) & 0xFFFFFFFFL;
    }

    /** The index already an `int`; see {@link NtsView#atInt}. */
    public static void setAt(NtsViewU32 view, int index, double v) {
        setInt(view, index, NtsRuntime.toInt32(v));
    }

    /**
     * The element as the JVM holds it: the wrapped representation, in which a
     * `u32` above 2^31 is the negative `int` with its bits.
     *
     * <p>`getAt` answers the unsigned value, up to 4294967295, by widening
     * this. The other way round fails: `d2i` *saturates*, so narrowing
     * 3000000000 gives 2147483647 rather than the wrapped -1294967296.
     */
    public static int getInt(NtsViewU32 view, int index) {
        int a = atInt(view, index);
        return load(view.buffer.bytes, a);
    }

    /**
     * <p>The store, for a value already held as an `int`, which for this view
     * is the wrapped representation: a `u32` above 2^31 is the negative `int`
     * with its bits, and those bits are the four bytes stored. `setAt` converts
     * a `double` with ToInt32 -- ToUint32's bits -- and stores here.
     */
    public static void setInt(NtsViewU32 view, int index, int value) {
        int a = atInt(view, index);
        store(view.buffer.bytes, a, value);
    }

    /** A read the middle end proved in range; see {@link NtsView#atProved}. */
    public static int getProved(NtsViewU32 view, int index) {
        return load(view.buffer.bytes, atProved(view, index));
    }

    /** A store the middle end proved in range; see {@link NtsView#atProved}. */
    public static void setProved(NtsViewU32 view, int index, int value) {
        store(view.buffer.bytes, atProved(view, index), value);
    }

    /** The element at byte `a`, as `getInt` answers it: every read goes through here. */
    private static int load(byte[] b, int a) {
        return (b[a] & 0xFF) | ((b[a + 1] & 0xFF) << 8) | ((b[a + 2] & 0xFF) << 16) | (b[a + 3] << 24);
    }

    /** And every store, of an `int` whose low bits are the element's. */
    private static void store(byte[] b, int a, int value) {
        b[a] = (byte) value; b[a + 1] = (byte) (value >> 8); b[a + 2] = (byte) (value >> 16); b[a + 3] = (byte) (value >> 24);
    }

    /** A view of the same buffer, not a copy. */
    public static NtsViewU32 subarray(NtsViewU32 view, double begin, double end) {
        int n = count(view);
        int from = relative(begin, n);
        int to = relative(end, n);
        return view.like(view.buffer, view.offset + from * 4, Math.max(0, to - from));
    }

    /** {@code count} elements of zero, in a buffer of their own and of
     * {@code view}'s class: what `map` and `filter` fill. */
    public static NtsViewU32 blank(NtsViewU32 view, double count) {
        return view.like(NtsBuffer.allocate(count * 4), 0, (int) count);
    }

    /** A copy, in a buffer of its own. */
    public static NtsViewU32 slice(NtsViewU32 view, double begin, double end) {
        int n = count(view);
        int from = relative(begin, n);
        int to = relative(end, n);
        int taken = Math.max(0, to - from);
        NtsViewU32 out = view.like(NtsBuffer.allocate((double) taken * 4), 0, taken);
        System.arraycopy(view.buffer.bytes, view.offset + from * 4,
            out.buffer.bytes, 0, taken * 4);
        return out;
    }

    public static void fill(NtsViewU32 view, double v, double begin, double end) {
        int n = count(view);
        int from = relative(begin, n);
        int to = relative(end, n);
        for (int i = from; i < to; i++) { set(view, i, v); }
    }

    @Override double readAt(int index) { return getAt(this, index); }

    /** Java's `int` is signed, so the sign bit is flipped around the sort. */
    @Override void sortElements(int count) {
        byte[] b = buffer.bytes;
        int[] elements = new int[count];
        for (int i = 0, a = offset; i < count; i++, a += 4) { elements[i] = load(b, a) ^ Integer.MIN_VALUE; }
        java.util.Arrays.sort(elements);
        for (int i = 0, a = offset; i < count; i++, a += 4) { store(b, a, elements[i] ^ Integer.MIN_VALUE); }
    }

    @Override void writeAt(int index, double value) { setAt(this, index, value); }
}
