package nts.rt;

/** `Uint8Array`: 1-byte elements over an {@link NtsBuffer}.
 *
 * <p>The same store as `Int8Array`; only the read differs, because the bits are the same and the interpretation is not. */
public class NtsViewU8 extends NtsView {
    protected NtsViewU8(NtsBuffer buffer, int offset, int declared) { super(buffer, offset, declared, 0); }

    /** The runtime helper's original arguments, validated without allocating
     * an intermediate view. Generated subclasses delegate this constructor. */
    protected NtsViewU8(NtsBuffer buffer, double byteOffset, double length,
                        double kind, boolean tracking) {
        this(buffer, NtsBuffer.toIndex(byteOffset, "byteOffset"),
            tracking ? -1 : NtsBuffer.toIndex(length, "length"));
        check(buffer, this.offset, this.declared, 1);
    }

    /** The view {@code subarray} and {@code slice} make: of this view's own
     * class, which a class extending a typed array overrides to make its own
     * (JavaScript's species). */
    protected NtsViewU8 like(NtsBuffer buffer, int offset, int declared) {
        return new NtsViewU8(buffer, offset, declared);
    }

    /** Tracks the buffer's length. */
    public static NtsViewU8 over(NtsBuffer buffer, double byteOffset) {
        return new NtsViewU8(buffer, byteOffset, 0, 0, true);
    }

    /** A fixed number of elements. */
    public static NtsViewU8 part(NtsBuffer buffer, double byteOffset, double length) {
        return new NtsViewU8(buffer, byteOffset, length, 0, false);
    }

    /** `new Uint8Array(n)`: its own buffer, zero filled. */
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
    public static NtsViewU8 create(NtsBuffer buffer, double byteOffset, double length,
                            double kind, boolean tracking) {
        return new NtsViewU8(buffer, byteOffset, length, kind, tracking);
    }

    public static NtsViewU8 of(double length) {
        int n = NtsBuffer.toIndex(length, "length");
        return new NtsViewU8(NtsBuffer.allocate((double) n * 1), 0, n);
    }

    public static double get(NtsViewU8 view, double index) {
        int a = at(view, index);
        return load(view.buffer.bytes, a);
    }

    public static void set(NtsViewU8 view, double index, double v) {
        int a = at(view, index);
        store(view.buffer.bytes, a, NtsRuntime.toInt32(v));
    }

    /** The index already an `int`; see {@link NtsView#atInt}. */
    public static double getAt(NtsViewU8 view, int index) {
        return getInt(view, index);
    }

    /** The index already an `int`; see {@link NtsView#atInt}. */
    public static void setAt(NtsViewU8 view, int index, double v) {
        setInt(view, index, NtsRuntime.toInt32(v));
    }

    /**
     * The element as the JVM holds it, for the indexing path.
     *
     * <p>`getAt` answers in a `double` because that is what the language reads
     * out of a typed array, but HIR types `array.get xs[i]` as the *element* --
     * `u8`, which is an `I` here -- so a backend that used `getAt` would emit a
     * `d2i` per element to undo a widening the runtime had just done. `getAt`
     * is this, widened.
     */
    public static int getInt(NtsViewU8 view, int index) {
        int a = atInt(view, index);
        return load(view.buffer.bytes, a);
    }

    /**
     * <p>The store, for a value already held as an `int`; `setAt` converts a
     * `double` with ToInt32 and stores here, so the conversion stays in one
     * place. An `int`'s own low bits are what ToInt32 then the element's
     * width keep -- `u8[i] = 300` stores 44 by either door, and only `setAt`
     * has a NaN to make 0. This used to widen the `int` and go through
     * `setAt`, which ran ToInt32 on every element a second time: `node-utf8`'s
     * encoder stores ten bytes a character this way.
     */
    public static void setInt(NtsViewU8 view, int index, int value) {
        int a = atInt(view, index);
        store(view.buffer.bytes, a, value);
    }

    /** A read the middle end proved in range; see {@link NtsView#atProved}. */
    public static int getProved(NtsViewU8 view, int index) {
        return load(view.buffer.bytes, atProved(view, index));
    }

    /** A store the middle end proved in range; see {@link NtsView#atProved}. */
    public static void setProved(NtsViewU8 view, int index, int value) {
        store(view.buffer.bytes, atProved(view, index), value);
    }

    /** The element at byte `a`, as `getInt` answers it: every read goes through here. */
    private static int load(byte[] b, int a) {
        return b[a] & 0xFF;
    }

    /** And every store, of an `int` whose low bits are the element's. */
    private static void store(byte[] b, int a, int value) {
        b[a] = (byte) value;
    }

    /** A view of the same buffer, not a copy. */
    public static NtsViewU8 subarray(NtsViewU8 view, double begin, double end) {
        int n = count(view);
        int from = relative(begin, n);
        int to = relative(end, n);
        return view.like(view.buffer, view.offset + from * 1, Math.max(0, to - from));
    }

    /** {@code count} elements of zero, in a buffer of their own and of
     * {@code view}'s class: what `map` and `filter` fill. */
    public static NtsViewU8 blank(NtsViewU8 view, double count) {
        return view.like(NtsBuffer.allocate(count * 1), 0, (int) count);
    }

    /** A copy, in a buffer of its own. */
    public static NtsViewU8 slice(NtsViewU8 view, double begin, double end) {
        int n = count(view);
        int from = relative(begin, n);
        int to = relative(end, n);
        int taken = Math.max(0, to - from);
        NtsViewU8 out = view.like(NtsBuffer.allocate((double) taken * 1), 0, taken);
        System.arraycopy(view.buffer.bytes, view.offset + from * 1,
            out.buffer.bytes, 0, taken * 1);
        return out;
    }

    public static void fill(NtsViewU8 view, double v, double begin, double end) {
        int n = count(view);
        int from = relative(begin, n);
        int to = relative(end, n);
        for (int i = from; i < to; i++) { set(view, i, v); }
    }

    @Override double readAt(int index) { return getAt(this, index); }

    @Override void sortElements(int count) { sortBytes(count, 0); }

    @Override void writeAt(int index, double value) { setAt(this, index, value); }

    /**
     * A Java {@code byte[]} copied into a view of its own.
     *
     * <p><strong>A copy, and it has to be.</strong> A view is a window onto an
     * {@link NtsBuffer}, which is {@code byte[]}-backed so that two views of
     * different widths can share one buffer and {@code subarray} can alias.
     * A Java {@code byte[]} is none of those things -- it has no buffer, no
     * byte offset, and nothing to alias against -- so there is no store to
     * adopt, only elements to move.
     *
     * <p>Measured before being accepted: a bulk copy of this shape runs at
     * 0.04 ns per element, far below the call that produced the array. The
     * loop below is the simple form; if a profile ever asks, the bulk path is
     * {@code ByteBuffer.asIntBuffer().put} and its equivalents.
     */
    public static NtsViewU8 from(byte[] xs) {
        if (xs == null) { return of(0); }
        NtsViewU8 view = of(xs.length);
        for (int i = 0; i < xs.length; i++) { setAt(view, i, xs[i]); }
        return view;
    }

    /**
     * A window on part of a Java array, for a callback delivered through the
     * inbox.
     *
     * <p>{@link NtsForeign#postBytes} carries an offset and a length beside the
     * array, so a callback that read the whole of it would be ignoring two of
     * its own parameters -- correct only for as long as every poster happens to
     * pass the whole array, and silently wrong the first time one does not.
     *
     * <p>A copy, like {@link #from(byte[])}: a view is a window onto an
     * `NtsBuffer` and a Java array is not one. Out of range is clamped rather
     * than thrown, because this runs on a lane draining an inbox, where a throw
     * is a lane that stops rather than a call that fails.
     */
    public static NtsViewU8 from(byte[] xs, double offset, double length) {
        if (xs == null) { return of(0); }
        int at = offset < 0 ? 0 : offset > xs.length ? xs.length : (int) offset;
        int want = length < 0 ? 0 : (int) length;
        int count = Math.min(want, xs.length - at);
        NtsViewU8 view = of(count);
        for (int i = 0; i < count; i++) { setAt(view, i, xs[at + i]); }
        return view;
    }
}
