package nts.rt;

import java.util.Arrays;

/** Dense growable boolean storage; public double-valued ABI is unchanged. */
public final class NtsArrayZ {
    private static final boolean[] EMPTY = new boolean[0];
    /**
     * The storage, reachable from generated code.
     *
     * <p>An `array.get` the middle end emitted `checked: false` reads this
     * directly rather than through {@link #get}. Not an encapsulation the
     * wrapper gave up lightly: going through the helper costs 25% of
     * `array-predicates`, because the bounds test against a *field* is what
     * stops C2 treating the walk as a counted loop -- and a loop it will not
     * count is one it will not unroll, vectorise, or hoist this very field
     * out of. Reading it inline, C2 hoists it itself.
     */
    public boolean[] items;
    int length;
    // An adopted foreign backing is shared until the wrapper's first shape
    // change, which copies it; after that the wrapper owns its storage.
    // While shared, the length equals the backing's size (adopt takes the
    // whole array, and every shrink detaches first), so growth always
    // reallocates, and reallocation is a detach. Element writes and in-place
    // reorders stay on the shared backing.
    private boolean shared;

    private NtsArrayZ(boolean[] items, int length) { this.items = items; this.length = length; }


    /**
     * The same construction with an integral length, which needs no round trip.
     *
     * The generated code computes a length in an `i64`, and with only a
     * `double` overload to reach it emitted `d2l; l2d` around the call so that
     * `of` could narrow it back with `(int) n`. `array-predicates` does that
     * per `filter`. Same defect as the subscript's, in the constructor.
     */
    public static NtsArrayZ of(long n) {
        int count = n <= 0 ? 0 : (n >= NtsArrays.MAX_ARRAY ? NtsArrays.MAX_ARRAY : (int) n);
        return new NtsArrayZ(count == 0 ? EMPTY : new boolean[count], count);
    }

    public static NtsArrayZ of(int n) {
        int count = Math.max(0, n);
        return new NtsArrayZ(count == 0 ? EMPTY : new boolean[count], count);
    }

    public static NtsArrayZ of(double n) {
        int count = Math.max(0, (int) n);
        return new NtsArrayZ(count == 0 ? EMPTY : new boolean[count], count);
    }
    public static NtsArrayZ empty() { return new NtsArrayZ(EMPTY, 0); }
    public static double length(NtsArrayZ a) { return a.length; }
    /**
     * The same length where the middle end asked for an integer.
     *
     * <p>`array.len` is an `i32` upstream now, and the only way to it was a
     * helper returning `double`, so a length went `getfield; i2d` and the
     * caller put it back with `d2i`. The same round trip the subscript and
     * the constructor were given overloads to avoid, in the third place it
     * occurs.
     */
    public static int count(NtsArrayZ a) { return a.length; }
    /**
     * Read, refusing an index outside the array rather than reading past it.
     *
     * <p>The subscript is emitted {@code checked: false} where the middle end
     * proved the index in range, and a {@code !} can make that proof a lie --
     * `xs[0]!` on an empty array. The C lane refuses those, seventeen of them
     * in {@code examples/growable}, so this lane has to refuse them too or the
     * two disagree about what the program *did*.
     *
     * <p>{@code a.items[(int) at]} was wrong twice over. Past the capacity it
     * threw an {@code ArrayIndexOutOfBoundsException}, which reads as a crash;
     * and *inside* the capacity but past the length it returned a stale slot
     * from a previous grow, which is a wrong answer with no exception at all.
     * Bounding by {@code a.length} answers both.
     */

    public static boolean get(NtsArrayZ a, int at) {
        if (at >= 0 && at < a.length) { return a.items[at]; }
        NtsRuntime.outOfRange((double) at, a.length);
        return false;
    }

    public static boolean get(NtsArrayZ a, double at) {
        // **Integral as well as in range**, because only a *checked* read
        // comes here: an index not held as an `int` -- a `double`, or an
        // `i64` widened to one -- whose element the middle end did not
        // prove. `xs[1.5]` is no element, and `(int) 1.5` read `xs[1]`
        // (tests/outcomes/a-pushed-string-array-read-at-a-fractional-index-
        // on-the-jvm). This test was dropped (b9ef817d9) while unchecked
        // reads called this overload too, and cost `growth-grown` 26% there;
        // the next day they got a path of their own (`proved_growable_read`
        // reads `items`, fcba8dd5d), and the premise went with them.
        int i = (int) at;
        if (i == at && i >= 0 && i < a.length) { return a.items[i]; }
        NtsRuntime.outOfRange(at, a.length);
        return false;
    }

    public static void set(NtsArrayZ a, double at, boolean value) {
        int i = NtsArrays.writableSlot(at, a.length);
        if (i == a.length) {
            reserve(a, NtsArrays.checkedLength((long) i + 1));
            a.length = i + 1;
        }
        a.items[i] = value;
    }

    /**
     * {@link #set(NtsArrayZ, double, boolean)} for a subscript the compiler
     * holds as an `int`, as {@link #get(NtsArrayZ, int)} is for a read: a
     * write inside the length stores in place, and only an append or a
     * refusal takes the `double` form, which is the one that decides them.
     */
    public static void set(NtsArrayZ a, int at, boolean value) {
        if (at >= 0 && at < a.length) { a.items[at] = value; return; }
        set(a, (double) at, value);
    }
    private static void reserve(NtsArrayZ a, int wanted) {
        if (wanted > a.items.length) {
            a.items = Arrays.copyOf(a.items, NtsArrays.growCapacity(a.items.length, wanted));
            a.shared = false;
        }
    }
    private void detach() {
        if (shared) {
            items = items.clone();
            shared = false;
        }
    }
    public static double push(NtsArrayZ a, boolean value) {
        // The append `NtsArrayD` was given and this one was not: in `int`, with
        // one read of `items`. It widened `a.length + 1` to a `long` so
        // `checkedLength` could range-check it and narrow it back, then reached
        // `a.items` twice more -- once through `reserve` and once to store.
        // `a.length` is a non-negative `int` over a `boolean[]`, so the only value that
        // can overflow is `MAX_ARRAY` itself, and only a grow can reach it.
        int length = a.length;
        boolean[] items = a.items;
        if (length == items.length) {
            if (length >= NtsArrays.MAX_ARRAY) {
                throw new OutOfMemoryError("array capacity exhausted");
            }
            items = Arrays.copyOf(items, NtsArrays.growCapacity(items.length, length + 1));
            a.items = items;
            a.shared = false;
        }
        items[length] = value;
        a.length = length + 1;
        return length + 1;
    }
    /** The nonempty precondition is supplied by lowering; use popValue otherwise. */

    /**
     * `arr.length = n`, in place.
     *
     * <p>JavaScript uses a length assignment to truncate, and the corpus does
     * it 62 times -- a loop writes survivors to a cursor, then cuts the tail.
     * The obvious alternative is {@code splice(a, n, len - n)}, which hands
     * back the removed run as a **new array**: an allocation JavaScript does
     * not make, once per compaction, in code whose whole purpose is to avoid
     * allocating.
     *
     * <p><b>Growing is refused rather than answered.</b> {@code arr.length = n}
     * with {@code n} past the end produces holes, and a hole has no
     * representation in this compiler at all -- so refusing is not the safer of
     * two answers, it is the only available one until there is a hole. All 62
     * corpus sites shrink, so the refusal costs nothing today and is here so
     * the feature is not half-answered silently.
     *
     * <p>A non-integral or negative length is a {@code RangeError} in
     * JavaScript and is refused for the same reason.
     */
    public static void setLength(NtsArrayZ a, double n) {
        // **The bound is 2^32-1, not Integer.MAX_VALUE, and the difference is a
        // real input.** JavaScript's rule is that `ToUint32(n)` must equal `n`,
        // so `xs.length = 4294967295` is a *valid* length node accepts -- it
        // grows and makes holes. Casting straight to `int` saturates at
        // 2147483647, which then fails the `want != n` test and refuses it as a
        // RangeError: the right outcome reached by the wrong rule, and reported
        // as the language's objection when it is ours. Checked against node,
        // which throws for 1.5, -1, NaN and 2^32, and accepts 2^32-1.
        if (!(n >= 0 && n <= 4294967295.0) || n != Math.floor(n)) {
            // **JavaScript's rule, not ours.** `xs.length = 1.5` and
            // `xs.length = -1` throw `RangeError` in node, so refusing here is
            // spec compliance and the message says whose rule it is. The growth
            // refusal below is the opposite: node accepts it happily and
            // produces holes, and we decline because a hole has no
            // representation in this backend at all. Conflating the two would
            // make a deliberate boundary read as conformance.
            throw new NtsRefusal(
                "RangeError: invalid array length -- `length` must be a non-negative integer, got "
                + n);
        }
        long want64 = (long) n;
        if (want64 > a.length) {
            throw new NtsRefusal(
                "growing an array by assigning `length` would create holes, which this compiler "
                + "has no representation for -- length " + a.length + " to " + want64);
        }
        int want = (int) want64;
        if (want == a.length) {
            return;
        }
        a.detach();
        a.length = want;
    }

    public static boolean pop(NtsArrayZ a) {
        int n = a.length - 1;
        boolean last = a.items[n];
        a.detach();
        a.items[n] = false;
        a.length = n;
        return last;
    }
    public static boolean shift(NtsArrayZ a) {
        boolean first = a.items[0];
        int n = a.length - 1;
        a.detach();
        System.arraycopy(a.items, 1, a.items, 0, n);
        a.items[n] = false;
        a.length = n;
        return first;
    }
    public static double unshift(NtsArrayZ a, boolean value) {
        int n = NtsArrays.checkedLength((long) a.length + 1);
        reserve(a, n);
        System.arraycopy(a.items, 0, a.items, 1, a.length);
        a.items[0] = value;
        a.length = n;
        return n;
    }
    public static boolean at(NtsArrayZ a, double index) {
        int i = NtsArrays.offset(index, a.length);
        return i < 0 ? false : a.items[i];
    }
    /** The index as an `int` -- see `NtsArrayD.indexOfI` for why this pair exists. */
    public static int indexOfI(NtsArrayZ a, boolean value) {
        boolean[] items = a.items;
        for (int i = 0, n = a.length; i < n; i++) {
            if (items[i] == value) { return i; }
        }
        return -1;
    }
    public static int lastIndexOfI(NtsArrayZ a, boolean value) {
        boolean[] items = a.items;
        for (int i = a.length - 1; i >= 0; i--) {
            if (items[i] == value) { return i; }
        }
        return -1;
    }
    public static double indexOf(NtsArrayZ a, boolean value) {
        return indexOfI(a, value);
    }
    public static double lastIndexOf(NtsArrayZ a, boolean value) {
        return lastIndexOfI(a, value);
    }
    public static boolean includes(NtsArrayZ a, boolean value) {
        return indexOf(a, value) >= 0.0;
    }
    public static NtsArrayZ fill(NtsArrayZ a, boolean value) {
        Arrays.fill(a.items, 0, a.length, value);
        return a;
    }
    public static NtsArrayZ reverse(NtsArrayZ a) {
        boolean[] items = a.items;
        for (int i = 0, j = a.length - 1; i < j; i++, j--) {
            boolean swap = items[i]; items[i] = items[j]; items[j] = swap;
        }
        return a;
    }
    public static NtsArrayZ slice(NtsArrayZ a, double from, double to) {
        int start = NtsArrays.clamp(from, a.length);
        int end = Math.max(start, NtsArrays.clamp(to, a.length));
        return new NtsArrayZ(start == end ? EMPTY : Arrays.copyOfRange(a.items, start, end), end - start);
    }
    public static NtsArrayZ concat(NtsArrayZ a, NtsArrayZ b) {
        int n = NtsArrays.checkedLength((long) a.length + b.length);
        boolean[] joined = n == 0 ? EMPTY : new boolean[n];
        System.arraycopy(a.items, 0, joined, 0, a.length);
        System.arraycopy(b.items, 0, joined, a.length, b.length);
        return new NtsArrayZ(joined, n);
    }
    public static NtsArrayZ extend(NtsArrayZ a, NtsArrayZ b) {
        int old = a.length;
        int extra = b.length;
        int n = NtsArrays.checkedLength((long) old + extra);
        reserve(a, n);
        // arraycopy supports overlap; a.extend(a) is valid.
        System.arraycopy(b.items, 0, a.items, old, extra);
        a.length = n;
        return a;
    }
    public static void keepFirst(NtsArrayZ a, double count) {
        int keep = Math.max(0, Math.min((int) count, a.length));
        if (keep == a.length) return;
        a.detach();
        Arrays.fill(a.items, keep, a.length, false);
        a.length = keep;
    }
    /** `splice`'s inserts: `count` empty slots at `at`, which the caller fills. */
    public static double open(NtsArrayZ a, double at, double count) {
        int start = NtsArrays.clamp(at, a.length);
        int room = (int) count;
        int n = NtsArrays.checkedLength((long) a.length + room);
        reserve(a, n);
        System.arraycopy(a.items, start, a.items, start + room, a.length - start);
        Arrays.fill(a.items, start, start + room, false);
        a.length = n;
        return start;
    }
    public static NtsArrayZ splice(NtsArrayZ a, double at, double count) {
        int start = NtsArrays.clamp(at, a.length);
        int removed = Math.max(0, Math.min((int) count, a.length - start));
        NtsArrayZ taken = new NtsArrayZ(removed == 0 ? EMPTY :
            Arrays.copyOfRange(a.items, start, start + removed), removed);
        if (removed != 0) {
            int old = a.length;
            a.detach();
            System.arraycopy(a.items, start + removed, a.items, start, old - start - removed);
            a.length = old - removed;
            Arrays.fill(a.items, a.length, old, false);
        }
        return taken;
    }
    public static String joinStr(NtsArrayZ a, String separator) {
        int n = a.length;
        if (n == 0) { return ""; }
        StringBuilder out = new StringBuilder(NtsArrays.joinCapacity(n, separator, 5));
        for (int i = 0; i < n; i++) {
            if (i != 0) { out.append(separator); }
            out.append(a.items[i]);
        }
        return out.toString();
    }
    public static NtsValue popValue(NtsArrayZ a) {
        return a.length == 0 ? NtsValue.UNDEFINED_VALUE : NtsValue.ofBoolean(pop(a));
    }
    public static NtsValue shiftValue(NtsArrayZ a) {
        return a.length == 0 ? NtsValue.UNDEFINED_VALUE : NtsValue.ofBoolean(shift(a));
    }
    public static NtsValue atValue(NtsArrayZ a, double index) {
        int i = NtsArrays.offset(index, a.length);
        return i < 0 ? NtsValue.UNDEFINED_VALUE : NtsValue.ofBoolean(a.items[i]);
    }

    /** A Java {@code boolean[]}, used directly; see {@link NtsArrayL#adopt}. */
    public static NtsArrayZ adopt(boolean[] items) {
        NtsArrayZ adopted = new NtsArrayZ(items == null ? EMPTY : items, items == null ? 0 : items.length);
        adopted.shared = items != null;
        return adopted;
    }
}
