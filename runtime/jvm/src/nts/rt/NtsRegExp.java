// Generated from a member-templates source by generate-members.ts. Do not edit.
package nts.rt;

/** A literal evaluation owns its index and shares its generated matcher. */
public final class NtsRegExp implements NtsPrintable {
    /** One immutable descriptor per source pattern and flags. */
    public abstract static class Matcher {
        private final boolean updatesIndex;
        private final String text;

        protected Matcher(boolean updatesIndex, String text) {
            this.updatesIndex = updatesIndex;
            this.text = text;
        }

        /** Return the UTF-16 end of the first match, or -1. */
        protected abstract int search(String input, int start);
    }

    private final Matcher matcher;
    private double lastIndex;

    private NtsRegExp(Matcher matcher) {
        this.matcher = matcher;
    }

    public static NtsRegExp literal(Matcher matcher) {
        return new NtsRegExp(matcher);
    }

    @Override
    public String ¢nts$print() {
        return matcher.text;
    }

    public static double lastIndex(NtsRegExp regexp) {
        return regexp.lastIndex;
    }

    public static void setLastIndex(NtsRegExp regexp, double index) {
        regexp.lastIndex = index;
    }

    public static boolean test(NtsRegExp regexp, String input) {
        Matcher matcher = regexp.matcher;
        if (!matcher.updatesIndex) {
            return matcher.search(input, 0) >= 0;
        }
        // Java casts NaN to zero and floors a positive finite value. Check
        // the double first so a saturated cast cannot become a valid index.
        double index = Math.floor(regexp.lastIndex);
        int end = index > input.length() ? -1 : matcher.search(input, (int) Math.max(0, index));
        regexp.lastIndex = end < 0 ? 0 : end;
        return end >= 0;
    }

    /** Whether an index points between the two units of a surrogate pair. */
    public static boolean splitsPair(String input, int at) {
        return at > 0 && at < input.length()
            && Character.isLowSurrogate(input.charAt(at))
            && Character.isHighSurrogate(input.charAt(at - 1));
    }
}
