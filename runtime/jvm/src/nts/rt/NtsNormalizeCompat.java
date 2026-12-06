package nts.rt;

/**
 * NFKC, NFKD and a form chosen at run time: {@link NtsNormalize} over the
 * compatibility tables as well as the canonical ones.
 *
 * <p>The one class that names {@link NtsNormalizeCompatTables}. An emitted
 * program ships it, and those tables, only when its own classes name this
 * class; one that normalizes only to NFC or NFD ships the canonical half alone.
 * The tables load with the first lookup, so text below every floor never
 * loads them.
 */
public final class NtsNormalizeCompat extends NtsNormalize.Compat {
    private static final NtsNormalizeCompat TABLES = new NtsNormalizeCompat();

    private NtsNormalizeCompat() {}

    @Override
    int lookup(int c) {
        return NtsNormalize.lookup(NtsNormalizeCompatTables.COMPATIBILITY_TOP,
            NtsNormalizeCompatTables.COMPATIBILITY_MID, NtsNormalizeCompatTables.COMPATIBILITY_DATA, c);
    }

    @Override
    char[] pool() {
        return NtsNormalizeCompatTables.COMPATIBILITY_POOL;
    }

    /** {@code String.prototype.normalize("NFKC")}. */
    public static String nfkc(String s) {
        return NtsNormalize.normalize(s, NtsNormalize.NFKC, TABLES);
    }

    /** {@code String.prototype.normalize("NFKD")}. */
    public static String nfkd(String s) {
        return NtsNormalize.normalize(s, NtsNormalize.NFKD, TABLES);
    }

    /** A form chosen at run time, already checked by `NtsRuntime.strNormalizationForm`. */
    public static String normalize(String s, double form) {
        return NtsNormalize.normalize(s, (int) form, TABLES);
    }
}
