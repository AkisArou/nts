package nts.rt;

/**
 * A JavaScript `Map`, and a `java.util.Map` with no conversion between them.
 *
 * <p>The storage is {@link NtsTable}; this class is the Java-facing view of it.
 * **The split is what makes `Set` work.** One class used to serve both, carrying
 * a boolean for which it was, and it therefore implemented `java.util.Map`
 * whichever it was -- so a TypeScript `Set` reached Java as a `Map` whose values
 * equalled its keys. Coherent, and not what the TypeScript said.
 *
 * <p>The two cannot be one class: `Map.remove(Object)` returns `V` and
 * `Set.remove(Object)` returns `boolean`, and `javac` refuses a class
 * implementing both. The JVM does not -- a descriptor includes the return type,
 * so those are two methods, and `jvm-emitter/tests/runs.rs` builds such a class
 * and calls both. But this class is compiled by `javac`, so the split is the
 * answer available here, and it is the better one: the kind is now the type
 * rather than a bit, which is a compile error at every site that ignores it
 * instead of a silent wrong answer.
 */
public class NtsMap<K, V> extends NtsTable implements java.util.Map<K, V> {

    public NtsMap() { this(false, false); }

    NtsMap(boolean numberKeys, boolean numberValues) { super(numberKeys, numberValues, true); }

    public static NtsMap newMap(double kind) { return new NtsMap(); }

    /**
     * `new Map<number, V>()`: the keys in a number column. Chosen by the
     * emitter from the map's static type (`ops::table_constructor`), as
     * {@link #newMapOfNumbers} is; see {@link NtsTable} for what a column is.
     */
    public static NtsMap newMapOfNumberKeys(double kind) { return new NtsMap(true, false); }

    /** `new Map<number, number>()`: the keys and the values in number columns. */
    public static NtsMap newMapOfNumbers(double kind) { return new NtsMap(true, true); }

    /** `new Map<K, number>()` for keys of any other type: the values in a number column. */
    public static NtsMap newMapOfNumberValues(double kind) { return new NtsMap(false, true); }

    /** A dictionary, which is a `Map`'s storage printing as an object. */
    public static NtsMap newTable(double kind) { return new NtsDictionary(); }

    /** A `Record<string, number>`: a dictionary whose values are a number column. */
    public static NtsMap newTableOfNumberValues(double kind) { return new NtsDictionary(true); }

    public static NtsMap newNullPrototypeTable(double kind) { return new NtsDictionary.NullPrototype(false); }

    public static NtsMap newNullPrototypeTableOfNumberValues(double kind) { return new NtsDictionary.NullPrototype(true); }

    public static boolean hasNullPrototype(NtsMap table) { return table instanceof NtsDictionary.NullPrototype; }

    /**
     * Insert, and hand back the receiver.
     *
     * <p>The shared insertion is {@link NtsTable#insert}, which returns nothing:
     * all four of its returns were the receiver, so the value carried no
     * information. It is returned here rather than there so the descriptor says
     * `NtsMap` -- the backend stores this result into a slot typed by the HIR,
     * and `NtsTable` would need a checkcast at every call.
     */
    public static NtsMap set(NtsMap map, NtsValue key, NtsValue value) {
        insert(map, key, value);
        return map;
    }

    /** {@link #set} for an unboxed string key; see {@link NtsTable#getString}. */
    public static NtsMap setString(NtsMap map, String key, NtsValue value) {
        insertString(map, key, value);
        return map;
    }

    /** {@link #set} for an unboxed string key and an unboxed number value. */
    public static NtsMap setString(NtsMap map, String key, double value) {
        insertString(map, key, value);
        return map;
    }

    /** {@link #set} for a number key, unboxed. */
    public static NtsMap setNumber(NtsMap map, double key, NtsValue value) {
        map.store(map.slotForNumber(key), value);
        return map;
    }

    /** {@link #set} for a number key and a number value, both unboxed. */
    public static NtsMap setNumber(NtsMap map, double key, double value) {
        map.storeNumber(map.slotForNumber(key), value);
        return map;
    }

    /**
     * A shallow copy, which is a `Map` because the receiver is.
     *
     * <p>Split from the single `copy` that read the kind bit and branched. The
     * backend knows each call site's HIR type, so it picks this or
     * {@link NtsSet#copy} directly and nothing reads a flag.
     */
    public static NtsMap copy(NtsMap from) {
        NtsMap out = new NtsMap(from.numberKeys != null, from.numberValues != null);
        copyEntries(from, out);
        return out;
    }

    /**
     * `Object.assign(target, source)` between two dictionaries: every entry of
     * `source` written into `target`, in insertion order, and `target` answered
     * back because that is what the expression evaluates to.
     *
     * <p>The same walk `copy` does, against a table that already exists rather
     * than a new one -- which is the whole difference between a spread and an
     * assign. A later entry wins, because that is the order `Object.assign`
     * specifies and the order this loop writes in.
     *
     * <p>`used` is read once: `insert` into `target` cannot grow `source`, so the
     * bound cannot move under the walk. The C side re-reads its table every step
     * through `nts_map_next`, which it has to because an entry appended during a
     * walk is visible to node -- here the two tables are distinct, so neither
     * reading is observable.
     */
    public static NtsMap extend(NtsMap target, NtsMap source) {
        copyEntries(source, target);
        return target;
    }

    @Override public int size() { return count; }
    @Override public boolean isEmpty() { return count == 0; }
    @Override public boolean containsKey(Object key) { return has(this, fromJava(key)); }
    @Override @SuppressWarnings("unchecked")
    public V get(Object key) { return (V) toJava(get(this, fromJava(key))); }

    @Override
    @SuppressWarnings("unchecked")
    public V put(K key, V value) {
        NtsValue k = fromJava(key);
        V previous = (V) toJava(get(this, k));
        set(this, k, fromJava(value));
        return previous;
    }

    @Override
    @SuppressWarnings("unchecked")
    public V remove(Object key) {
        NtsValue k = fromJava(key);
        V previous = (V) toJava(get(this, k));
        delete(this, k);
        return previous;
    }

    @Override
    public void putAll(java.util.Map<? extends K, ? extends V> from) {
        for (java.util.Map.Entry<? extends K, ? extends V> entry : from.entrySet()) {
            put(entry.getKey(), entry.getValue());
        }
    }

    @Override public void clear() { clear(this); }

    @Override
    public boolean containsValue(Object value) {
        NtsValue wanted = fromJava(value);
        for (int at = nextI(this, 0); at >= 0; at = nextI(this, at + 1)) {
            if (sameKey(valueAtI(this, at), wanted)) { return true; }
        }
        return false;
    }

    @Override
    public java.util.Set<K> keySet() {
        return new java.util.AbstractSet<K>() {
            @Override public int size() { return count; }
            @Override public boolean contains(Object key) { return containsKey(key); }
            @Override
            public java.util.Iterator<K> iterator() {
                return new Cursor<K>() {
                    @Override @SuppressWarnings("unchecked")
                    K of(int absolute) { return (K) toJava(keyAtI(NtsMap.this, absolute)); }
                };
            }
        };
    }

    @Override
    public java.util.Collection<V> values() {
        return new java.util.AbstractCollection<V>() {
            @Override public int size() { return count; }
            @Override
            public java.util.Iterator<V> iterator() {
                return new Cursor<V>() {
                    @Override @SuppressWarnings("unchecked")
                    V of(int absolute) { return (V) toJava(valueAtI(NtsMap.this, absolute)); }
                };
            }
        };
    }

    @Override
    public java.util.Set<java.util.Map.Entry<K, V>> entrySet() {
        return new java.util.AbstractSet<java.util.Map.Entry<K, V>>() {
            @Override public int size() { return count; }
            @Override
            public java.util.Iterator<java.util.Map.Entry<K, V>> iterator() {
                return new Cursor<java.util.Map.Entry<K, V>>() {
                    @Override
                    @SuppressWarnings("unchecked")
                    java.util.Map.Entry<K, V> of(int absolute) {
                        return new java.util.AbstractMap.SimpleImmutableEntry<K, V>(
                            (K) toJava(keyAtI(NtsMap.this, absolute)),
                            (V) toJava(valueAtI(NtsMap.this, absolute)));
                    }
                };
            }
        };
    }

    /**
     * `Map.equals`, without `AbstractMap`'s per-element `Entry` allocation.
     *
     * <p>The contract is set equality of entries, which for two maps of equal
     * size is "every key of mine is present in theirs with an equal value" --
     * checkable by walking our own storage directly.
     */
    @Override
    public boolean equals(Object other) {
        if (other == this) { return true; }
        if (!(other instanceof java.util.Map)) { return false; }
        java.util.Map<?, ?> them = (java.util.Map<?, ?>) other;
        if (them.size() != count) { return false; }
        for (int at = nextI(this, 0); at >= 0; at = nextI(this, at + 1)) {
            Object key = toJava(keyAtI(this, at));
            Object mine = toJava(valueAtI(this, at));
            Object theirs = them.get(key);
            if (mine == null ? theirs != null || !them.containsKey(key) : !mine.equals(theirs)) {
                return false;
            }
        }
        return true;
    }

    /** `Map.hashCode`: the sum of the entries' hashes, order-independent by contract. */
    @Override
    public int hashCode() {
        int total = 0;
        for (int at = nextI(this, 0); at >= 0; at = nextI(this, at + 1)) {
            Object key = toJava(keyAtI(this, at));
            Object value = toJava(valueAtI(this, at));
            total += (key == null ? 0 : key.hashCode()) ^ (value == null ? 0 : value.hashCode());
        }
        return total;
    }

    /**
     * `{kind=session, state=open}`, which is what `AbstractMap` prints.
     *
     * <p>Neither this class nor `NtsSet` had one, so a Java caller printing a
     * table got `nts.rt.NtsMap@7662b902` -- an identity hash where every other
     * `java.util.Map` prints its contents. Found while checking that a `Set`
     * crossing looked right; the `Map` had been wrong since it first crossed.
     *
     * <p>Self-reference prints `(this Map)` rather than recursing, which is the
     * contract `AbstractMap` keeps and the only part of this that is not
     * obvious.
     */
    @Override
    public String toString() {
        StringBuilder out = new StringBuilder("{");
        boolean first = true;
        for (int at = nextI(this, 0); at >= 0; at = nextI(this, at + 1)) {
            if (!first) { out.append(", "); }
            first = false;
            Object key = toJava(keyAtI(this, at));
            Object value = toJava(valueAtI(this, at));
            out.append(key == this ? "(this Map)" : key);
            out.append('=');
            out.append(value == this ? "(this Map)" : value);
        }
        return out.append('}').toString();
    }
}
