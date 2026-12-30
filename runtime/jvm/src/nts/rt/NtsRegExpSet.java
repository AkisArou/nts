package nts.rt;

/** The shared matcher pool’s two-level BMP bitmap and supplementary ranges. */
public final class NtsRegExpSet {
    private final String pages;
    private final long[] blocks;
    private final int[] supplementary;
    private final int onlyUnit;

    public NtsRegExpSet(String pages, String blocks, String supplementary, int onlyUnit) {
        this.pages = pages;
        this.blocks = new long[blocks.length() / 4];
        for (int i = 0; i < this.blocks.length; i++) {
            int at = i * 4;
            this.blocks[i] = (long) blocks.charAt(at) << 48
                | (long) blocks.charAt(at + 1) << 32
                | (long) blocks.charAt(at + 2) << 16 | blocks.charAt(at + 3);
        }
        this.supplementary = decodeInts(supplementary);
        this.onlyUnit = onlyUnit;
    }

    public static int[] decodeInts(String units) {
        int[] values = new int[units.length() / 2];
        for (int i = 0; i < values.length; i++) {
            values[i] = units.charAt(2 * i) << 16 | units.charAt(2 * i + 1);
        }
        return values;
    }

    private boolean hasUnit(int unit) {
        int word = pages.charAt(unit >>> 8) * 4 + ((unit >>> 6) & 3);
        return (blocks[word] & (1L << unit)) != 0;
    }

    public boolean has(int point) {
        if (point < 0x10000) {
            return hasUnit(point);
        }
        int lo = 0;
        int hi = supplementary.length / 2;
        while (lo < hi) {
            int mid = (lo + hi) >>> 1;
            if (point < supplementary[2 * mid]) {
                hi = mid;
            } else if (point >= supplementary[2 * mid + 1]) {
                lo = mid + 1;
            } else {
                return true;
            }
        }
        return false;
    }

    /** Prefilters use UTF-16 units, including possible paired surrogates. */
    public int find(String input, int from) {
        if (onlyUnit >= 0) {
            return input.indexOf(onlyUnit, from);
        }
        int length = input.length();
        for (int at = from; at < length; at++) {
            if (hasUnit(input.charAt(at))) {
                return at;
            }
        }
        return -1;
    }
}
