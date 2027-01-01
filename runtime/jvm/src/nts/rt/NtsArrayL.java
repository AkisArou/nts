package nts.rt;

import java.util.Arrays;

/** Dense growable Object storage; public double-valued ABI is unchanged. */
public final class NtsArrayL {
    private static final Object[] EMPTY = new Object[0];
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
    public Object[] items;
    int length;
    // An adopted foreign backing is shared until the wrapper's first shape
    // change, which copies it; after that the wrapper owns its storage.
    // While shared, the length equals the backing's size (adopt takes the
    // whole array, and every shrink detaches first), so growth always
    // reallocates, and reallocation is a detach. Element writes and in-place
    // reorders stay on the shared backing.
    private boolean shared;
    /**
     * Whether the elements are erased values: an {@code unknown[]}, where every
     * other reference array -- a {@code string[]}, a {@code Box[]} -- is this
     * class too. C reads the same fact from its descriptor ({@code erased}),
     * and {@code h as unknown[]} checks it before trusting the array
     * ({@link NtsValue#arrayWithSlots}).
     *
     * <p><strong>False unless a factory for an array of values says
     * otherwise</strong>, so a path that builds one and forgets is a named
     * refusal of a real {@code unknown[]} rather than the silent wrong answer
     * this replaces: a number stored among a {@code string[]}'s strings.
     * The factories are {@code ofValues} (every array the compiler makes: a
     * literal, {@code new Array(n)}, a {@code map}'s result) and the copies
     * below, which keep their receiver's.
     */
    boolean values;
    /**
     * Whether the array has no kind yet: it is empty, and what is first
     * written says what it holds ({@link NtsValue#arrayWithSlots}). C's
     * {@code NTS_ARRAY_UNSET}.
     */
    boolean unset;
    /**
     * Whether the array was made of no kind, whatever it has been given since,
     * so that once it is empty the next write may give it another. C's
     * {@code NTS_ARRAY_KINDLESS}.
     */
    boolean kindless;
    /** Whether a null slot is {@code null}. C's {@code NTS_NULL_SLOTS}. */
    boolean nulls;
    /** The reference family recorded at construction for a checked reader. */
    byte referenceFamily;

    private NtsArrayL(Object[] items, int length) { this.items = items; this.length = length; }


    /**
     * The same construction with an integral length, which needs no round trip.
     *
     * The generated code computes a length in an `i64`, and with only a
     * `double` overload to reach it emitted `d2l; l2d` around the call so that
     * `of` could narrow it back with `(int) n`. `array-predicates` does that
     * per `filter`. Same defect as the subscript's, in the constructor.
     */
    public static NtsArrayL of(long n) {
        int count = n <= 0 ? 0 : (n >= NtsArrays.MAX_ARRAY ? NtsArrays.MAX_ARRAY : (int) n);
        return new NtsArrayL(count == 0 ? EMPTY : new Object[count], count);
    }

    public static NtsArrayL of(int n) {
        int count = Math.max(0, n);
        return new NtsArrayL(count == 0 ? EMPTY : new Object[count], count);
    }

    public static NtsArrayL of(double n) {
        int count = Math.max(0, (int) n);
        return new NtsArrayL(count == 0 ? EMPTY : new Object[count], count);
    }
    public static NtsArrayL empty() { return new NtsArrayL(EMPTY, 0); }

    /** Fixed arrays already carry their element class in their JVM type. */
    public static void markFamily(Object array, int family) {
        if (array instanceof NtsArrayL) {
            NtsArrayL refs = (NtsArrayL) array;
            if (!refs.kindless && !refs.unset && !refs.values) {
                refs.referenceFamily = (byte) family;
            }
        }
    }

    /** {@link #of(long)} for an {@code unknown[]}; see {@link #values}. */
    public static NtsArrayL ofValues(long n) { return holdingValues(of(n)); }
    public static NtsArrayL ofValues(int n) { return holdingValues(of(n)); }
    public static NtsArrayL ofValues(double n) { return holdingValues(of(n)); }

    /** {@code nts_array_unset}; see {@link #unset}. */
    public static NtsArrayL unset() {
        NtsArrayL a = empty();
        a.unset = true;
        return a;
    }

    private static NtsArrayL holdingValues(NtsArrayL a) {
        a.values = true;
        return a;
    }

    /** A copy holds what its source held. */
    private static NtsArrayL like(NtsArrayL source, NtsArrayL copy) {
        copy.values = source.values;
        copy.unset = source.unset;
        return copy;
    }
    public static double length(NtsArrayL a) { return a.length; }
    /**
     * The same length where the middle end asked for an integer.
     *
     * <p>`array.len` is an `i32` upstream now, and the only way to it was a
     * helper returning `double`, so a length went `getfield; i2d` and the
     * caller put it back with `d2i`. The same round trip the subscript and
     * the constructor were given overloads to avoid, in the third place it
     * occurs.
     */
    public static int count(NtsArrayL a) { return a.length; }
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

    public static Object get(NtsArrayL a, int at) {
        if (at >= 0 && at < a.length) { return a.items[at]; }
        NtsRuntime.outOfRange((double) at, a.length);
        return null;
    }

    public static Object get(NtsArrayL a, double at) {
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
        return null;
    }

    public static void set(NtsArrayL a, double at, Object value) {
        int i = (int) at;
        if (i == at && i >= 0 && i < a.length) {
            a.items[i] = value;
            return;
        }
        setOutside(a, at, value);
    }

    private static void setOutside(NtsArrayL a, double at, Object value) {
        int length = a.length;
        int i = at == length || !a.values
            ? NtsArrays.writableSlot(at, length) : NtsArrays.sparseSlot(at, length);
        reserve(a, NtsArrays.checkedLength((long) i + 1));
        if (i != length) {
            Arrays.fill(a.items, length, i, null);
        }
        a.length = i + 1;
        a.items[i] = value;
    }

    /** A store with a proved integer subscript. */
    public static void set(NtsArrayL a, int at, Object value) {
        if (at >= 0 && at < a.length) { a.items[at] = value; return; }
        setOutside(a, (double) at, value);
    }
    private static void reserve(NtsArrayL a, int wanted) {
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
    public static double push(NtsArrayL a, Object value) {
        // The append `NtsArrayD` was given and this one was not: in `int`, with
        // one read of `items`. It widened `a.length + 1` to a `long` so
        // `checkedLength` could range-check it and narrow it back, then reached
        // `a.items` twice more -- once through `reserve` and once to store.
        // `a.length` is a non-negative `int` over an `Object[]`, so the only value that
        // can overflow is `MAX_ARRAY` itself, and only a grow can reach it.
        int length = a.length;
        Object[] items = a.items;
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
    public static void setLength(NtsArrayL a, double n) {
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
        // Null the dropped slots. Under `NoGc` the platform collector owns
        // these objects, so a stale reference in the backing array keeps one
        // alive for as long as the array does -- which is the JVM's form of
        // the release the C lane does, and the same thing `pop` and `shift`
        // already do for the single element they drop.
        java.util.Arrays.fill(a.items, want, a.length, null);
        a.length = want;
    }

    /**
     * `length` of an array of erased values, whose empty slot is a hole: it
     * grows by empty slots, where {@link #setLength} has none to grow by.
     */
    public static void setLengthErased(NtsArrayL a, double n) {
        if (!(n > a.length && n <= 4294967295.0) || n != Math.floor(n)) {
            setLength(a, n);
            return;
        }
        int want = NtsArrays.checkedLength((long) n);
        a.detach();
        reserve(a, want);
        Arrays.fill(a.items, a.length, want, null);
        a.length = want;
    }

    /**
     * {@code nts_array_set_length_any}: `length` of an array whatever it holds.
     * Shorter, it keeps its kind. Only an array of values has slots to add.
     */
    public static void setLengthAny(NtsArrayL a, double n) {
        if (n > a.length) {
            NtsValue.arrayWithSlots(a, 2, 16, NtsValue.FILL);
        }
        if (a.values) {
            setLengthErased(a, n);
        } else {
            setLength(a, n);
        }
    }

    public static Object pop(NtsArrayL a) {
        int n = a.length - 1;
        Object last = a.items[n];
        a.detach();
        a.items[n] = null;
        a.length = n;
        return last;
    }
    public static Object shift(NtsArrayL a) {
        Object first = a.items[0];
        int n = a.length - 1;
        a.detach();
        System.arraycopy(a.items, 1, a.items, 0, n);
        a.items[n] = null;
        a.length = n;
        return first;
    }
    public static double unshift(NtsArrayL a, Object value) {
        int n = NtsArrays.checkedLength((long) a.length + 1);
        reserve(a, n);
        System.arraycopy(a.items, 0, a.items, 1, a.length);
        a.items[0] = value;
        a.length = n;
        return n;
    }
    public static Object at(NtsArrayL a, double index) {
        int i = NtsArrays.offset(index, a.length);
        return i < 0 ? null : a.items[i];
    }
    /** The index as an `int` -- see `NtsArrayD.indexOfI` for why this pair exists. */
    public static int indexOfI(NtsArrayL a, Object value) {
        Object[] items = a.items;
        for (int i = 0, n = a.length; i < n; i++) {
            if (items[i] == value) { return i; }
        }
        return -1;
    }
    public static int lastIndexOfI(NtsArrayL a, Object value) {
        Object[] items = a.items;
        for (int i = a.length - 1; i >= 0; i--) {
            if (items[i] == value) { return i; }
        }
        return -1;
    }
    public static double indexOf(NtsArrayL a, Object value) {
        return indexOfI(a, value);
    }
    public static double lastIndexOf(NtsArrayL a, Object value) {
        return lastIndexOfI(a, value);
    }
    public static boolean includes(NtsArrayL a, Object value) {
        return indexOf(a, value) >= 0.0;
    }
    public static NtsArrayL fill(NtsArrayL a, Object value) {
        Arrays.fill(a.items, 0, a.length, value);
        return a;
    }
    /** `xs.sort()` with no comparator, on a **growable** array of strings.
     *
     * The same answer as `NtsRuntime.arraySortStr(Object[])` and a separate
     * method because a growable array is a class with a backing store and a
     * length, not a Java array: sorting `items` whole would order the unused
     * tail in with the live elements. `Arrays.sort(a, from, to)` takes the
     * bounds, and is TimSort either way, so stability is the library's here
     * exactly as it is there.
     *
     * Elements are `String` because only a string array reaches this — the
     * lowering refuses every other element type by name. A null slot is the
     * absence `nullSlot` names, and the live elements are sorted by the one
     * routine the fixed array uses (`NtsRuntime.sortStrings`). */
    public static NtsArrayL sortStr(NtsArrayL a, int nullSlot) {
        NtsRuntime.sortStrings(a.items, a.length, nullSlot);
        return a;
    }

    /** The permutation is private, and its identity marks visited cycles. */
    public static void sortWriteback(NtsArrayL target, NtsArrayL snapshot, NtsArrayD order) {
        if (target == snapshot) {
            NtsRuntime.arraySortWriteback(target.items, snapshot.items, order.items, snapshot.length);
            return;
        }
        for (int i = 0; i < snapshot.length; i++) {
            Object value = snapshot.items[(int)order.items[i]];
            if (i < target.length) target.items[i] = value;
            else push(target, value);
        }
    }

    /** A fixed snapshot and order tape have exactly the slots the sort wrote. */
    public static void sortWriteback(NtsArrayL target, Object[] snapshot, int[] order) {
        for (int i = 0; i < snapshot.length; i++) {
            Object value = snapshot[order[i]];
            if (i < target.length) target.items[i] = value;
            else push(target, value);
        }
    }

    public static NtsArrayL reverse(NtsArrayL a) {
        Object[] items = a.items;
        for (int i = 0, j = a.length - 1; i < j; i++, j--) {
            Object swap = items[i]; items[i] = items[j]; items[j] = swap;
        }
        return a;
    }
    public static NtsArrayL slice(NtsArrayL a, double from, double to) {
        int start = NtsArrays.clamp(from, a.length);
        int end = Math.max(start, NtsArrays.clamp(to, a.length));
        return like(a, new NtsArrayL(start == end ? EMPTY : Arrays.copyOfRange(a.items, start, end), end - start));
    }
    public static NtsArrayL concat(NtsArrayL a, NtsArrayL b) {
        return concat(a, b.items, b.length);
    }
    public static NtsArrayL concat(NtsArrayL a, NtsTemplate b) {
        String[] cooked = b.cooked();
        return concat(a, cooked, cooked.length);
    }
    private static NtsArrayL concat(NtsArrayL a, Object[] items, int length) {
        int n = NtsArrays.checkedLength((long) a.length + length);
        Object[] joined = n == 0 ? EMPTY : new Object[n];
        System.arraycopy(a.items, 0, joined, 0, a.length);
        System.arraycopy(items, 0, joined, a.length, length);
        return like(a, new NtsArrayL(joined, n));
    }
    public static NtsArrayL extend(NtsArrayL a, NtsArrayL b) {
        int old = a.length;
        int extra = b.length;
        int n = NtsArrays.checkedLength((long) old + extra);
        reserve(a, n);
        // arraycopy supports overlap; a.extend(a) is valid.
        System.arraycopy(b.items, 0, a.items, old, extra);
        a.length = n;
        return a;
    }
    public static void keepFirst(NtsArrayL a, double count) {
        int keep = Math.max(0, Math.min((int) count, a.length));
        if (keep == a.length) return;
        a.detach();
        Arrays.fill(a.items, keep, a.length, null);
        a.length = keep;
    }
    /** `splice`'s inserts: `count` empty slots at `at`, which the caller fills. */
    public static double open(NtsArrayL a, double at, double count) {
        int start = NtsArrays.clamp(at, a.length);
        int room = (int) count;
        int n = NtsArrays.checkedLength((long) a.length + room);
        reserve(a, n);
        System.arraycopy(a.items, start, a.items, start + room, a.length - start);
        Arrays.fill(a.items, start, start + room, null);
        a.length = n;
        return start;
    }
    public static NtsArrayL splice(NtsArrayL a, double at, double count) {
        int start = NtsArrays.clamp(at, a.length);
        int removed = Math.max(0, Math.min((int) count, a.length - start));
        NtsArrayL taken = like(a, new NtsArrayL(removed == 0 ? EMPTY :
            Arrays.copyOfRange(a.items, start, start + removed), removed));
        if (removed != 0) {
            int old = a.length;
            a.detach();
            System.arraycopy(a.items, start + removed, a.items, start, old - start - removed);
            a.length = old - removed;
            Arrays.fill(a.items, a.length, old, null);
        }
        return taken;
    }
    public static String joinStr(NtsArrayL a, String separator) {
        int n = a.length;
        if (n == 0) { return ""; }
        StringBuilder out = new StringBuilder(NtsArrays.joinCapacity(n, separator, 8));
        for (int i = 0; i < n; i++) {
            if (i != 0) { out.append(separator); }
            // toString may re-enter the runtime and mutate this array.
            NtsRuntime.appendJoinElement(out, i < a.length ? a.items[i] : null);
        }
        return out.toString();
    }
    public static String joinStrBounded(NtsArrayL a, String separator, int limit) {
        return NtsArrays.joinText(a.items, a.length, separator, limit);
    }
    public static NtsValue popValue(NtsArrayL a) {
        return a.length == 0 ? NtsValue.UNDEFINED_VALUE : wrap(pop(a));
    }
    public static NtsValue shiftValue(NtsArrayL a) {
        return a.length == 0 ? NtsValue.UNDEFINED_VALUE : wrap(shift(a));
    }
    public static NtsValue atValue(NtsArrayL a, double index) {
        int i = NtsArrays.offset(index, a.length);
        return i < 0 ? NtsValue.UNDEFINED_VALUE : wrap(a.items[i]);
    }
    /**
     * `nts_array_at_element`: `xs.at(i)` on an array whose element admits
     * `null` and not `undefined`, answered erased, so a stored `null` and the
     * `undefined` past the end are two answers. `nullSlot` is the tag a null
     * slot reads as, as for {@link NtsValue#arrayElement}.
     */
    public static NtsValue atElement(NtsArrayL a, double index, int nullSlot) {
        int i = NtsArrays.offset(index, a.length);
        return i < 0 ? NtsValue.UNDEFINED_VALUE : NtsValue.held(a.items[i], nullSlot);
    }
    private static NtsValue wrap(Object element) {
        return element instanceof NtsValue ? (NtsValue) element : NtsValue.ofObject(element);
    }
    public static int indexOfStrI(NtsArrayL a, Object value) {
        for (int i = 0, n = a.length; i < n; i++) {
            if (java.util.Objects.equals(a.items[i], value)) { return i; }
        }
        return -1;
    }
    public static int lastIndexOfStrI(NtsArrayL a, Object value) {
        for (int i = a.length - 1; i >= 0; i--) {
            if (java.util.Objects.equals(a.items[i], value)) { return i; }
        }
        return -1;
    }
    public static double indexOfStr(NtsArrayL a, Object value) {
        return indexOfStrI(a, value);
    }
    public static double lastIndexOfStr(NtsArrayL a, Object value) {
        return lastIndexOfStrI(a, value);
    }
    public static boolean includesStr(NtsArrayL a, Object value) {
        return indexOfStr(a, value) >= 0.0;
    }
    /** The erased-needle forms -- see `NtsRuntime.arrayIndexOfStrValue` for the rule. */
    public static double indexOfStrValue(NtsArrayL a, NtsValue needle) {
        return needle.tag == NtsValue.STRING ? indexOfStr(a, needle.ref) : -1.0;
    }
    public static boolean includesStrValue(NtsArrayL a, NtsValue needle) {
        return needle.tag == NtsValue.STRING && includesStr(a, needle.ref);
    }

    /** The searches of an array of erased values -- see {@link NtsArrays#indexOfValue}. */
    public static double indexOfValue(NtsArrayL a, NtsValue needle) {
        return NtsArrays.indexOfValue(a.items, a.length, needle);
    }
    public static double lastIndexOfValue(NtsArrayL a, NtsValue needle) {
        return NtsArrays.lastIndexOfValue(a.items, a.length, needle);
    }
    public static boolean includesValue(NtsArrayL a, NtsValue needle) {
        return NtsArrays.includesValue(a.items, a.length, needle);
    }

    /** The ends and the element of an array of erased values, whose empty slot
     * is a hole and reads as `undefined`. */
    public static NtsValue popErased(NtsArrayL a) {
        return a.length == 0 ? NtsValue.UNDEFINED_VALUE : NtsValue.orUndefined((NtsValue) pop(a));
    }
    public static NtsValue shiftErased(NtsArrayL a) {
        return a.length == 0 ? NtsValue.UNDEFINED_VALUE : NtsValue.orUndefined((NtsValue) shift(a));
    }
    public static NtsValue atErased(NtsArrayL a, double index) {
        int i = NtsArrays.offset(index, a.length);
        return i < 0 ? NtsValue.UNDEFINED_VALUE : NtsValue.orUndefined((NtsValue) a.items[i]);
    }

    /** What an array of erased values knows of its holes -- see {@link NtsArrays#holeAt}. */
    public static boolean holeAt(NtsArrayL a, double index) {
        return NtsArrays.holeAt(a.items, a.length, index);
    }
    public static double presentFrom(NtsArrayL a, double index, double step) {
        return NtsArrays.presentFrom(a.items, a.length, index, step);
    }
    public static void holeChecked(NtsArrayL a, double index) {
        NtsArrays.holeChecked(a.items, a.length, index);
    }
    public static void holePut(NtsArrayL a, double index) { a.items[(int) index] = null; }
    public static void dense(NtsArrayL a) { NtsArrays.dense(a.items, a.length); }
    public static void holesMade(NtsArrayL a) { Arrays.fill(a.items, 0, a.length, null); }
    public static void holesFilled(NtsArrayL a) { NtsArrays.holesFilled(a.items, a.length); }
    public static boolean hasIndex(NtsArrayL a, double index) {
        return NtsArrays.hasIndex(a.items, a.length, index);
    }

    /** Storage only this runtime holds, which the wrapper owns from the start. */
    static NtsArrayL owning(Object[] items) {
        return new NtsArrayL(items, items.length);
    }

    /**
     * A Java array, used directly as this array's storage.
     *
     * <p><strong>Zero copy, because a {@code String[]} is an {@code Object[]}.</strong>
     * Java's array covariance is usually a hazard and is exactly the right
     * thing here: the elements are not touched and the wrapper is one
     * allocation.
     *
     * <p>Why a wrapper at all, when the array is already an array: {@code
     * arrays_can_grow} is whole-program, so one {@code push} anywhere puts
     * every array behind this class. That decision is about arrays this
     * compiler allocates; a jar's array is fixed. Adopting is how a foreign
     * array joins a representation it cannot be re-laid-out into -- the
     * alternative was refusing the call, and before that it was a frame that
     * said wrapper over a value that was a bare array, which the verifier
     * caught at class load and nothing caught before.
     *
     * <p>Element writes are visible on both sides until a length change
     * detaches the wrapper. A store of the wrong element type throws {@code
     * ArrayStoreException} at the store rather than corrupting the array,
     * which is the covariance hole doing the right thing.
     *
     * <p>Holds values ({@link #values}) only when the Java array is an
     * {@code NtsValue[]}. A Java method answering a plain {@code Object[]} for
     * a TypeScript {@code unknown[]} would be adopted unmarked, and refused by
     * name at a later {@code as unknown[]}: loud, and the place to mark it if
     * such a binding ever appears.
     */
    public static NtsArrayL adopt(Object[] items) {
        NtsArrayL adopted = new NtsArrayL(items == null ? EMPTY : items, items == null ? 0 : items.length);
        adopted.shared = items != null;
        adopted.values = items instanceof NtsValue[];
        return adopted;
    }
}
