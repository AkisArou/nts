package nts.rt;

/** Storage for a string whose mutable carrier belongs to one compiled slot. */
public final class NtsStringSlot implements CharSequence {
    private StringBuilder builder;
    private String snapshot;

    private NtsStringSlot(String seed) {
        snapshot = seed;
    }

    public static NtsStringSlot seed(String value) {
        return value == null ? null : new NtsStringSlot(value);
    }

    public static String snapshot(NtsStringSlot slot) {
        return slot == null ? null : slot.toString();
    }

    @Override public String toString() {
        String text = snapshot;
        if (text == null) {
            text = builder.toString();
            snapshot = text;
        }
        return text;
    }

    @Override public int length() {
        StringBuilder current = builder;
        return current != null ? current.length() : snapshot.length();
    }

    @Override public char charAt(int index) {
        StringBuilder current = builder;
        return current != null ? current.charAt(index) : snapshot.charAt(index);
    }

    @Override public CharSequence subSequence(int start, int end) {
        return toString().substring(start, end);
    }

    private StringBuilder startBuilder() {
        String text = snapshot;
        StringBuilder current = text.isEmpty() ? new StringBuilder() : new StringBuilder(text);
        builder = current;
        return current;
    }

    private void appendPiece(StringBuilder current, String piece) {
        current.append(piece);
        snapshot = null;
    }

    public NtsStringSlot append(String piece) {
        // String.concat requires a string, and an empty piece changes nothing.
        if (!piece.isEmpty()) {
            StringBuilder current = builder;
            appendPiece(current == null ? startBuilder() : current, piece);
        }
        return this;
    }

    public static NtsStringSlot appendWithin(NtsStringSlot slot, String piece, int limit) {
        if (slot == null || piece == null) return null;
        StringBuilder current = slot.builder;
        int length = current == null ? slot.snapshot.length() : current.length();
        int units = piece.length();
        if ((long) length + units > limit) return null;
        if (units != 0) {
            slot.appendPiece(current == null ? slot.startBuilder() : current, piece);
        }
        return slot;
    }

    public static NtsStringSlot appendCharCode(NtsStringSlot slot, double code) {
        return slot.appendUnit(slot.builder, code);
    }

    public static NtsStringSlot appendCharCodeWithin(NtsStringSlot slot, double code, int limit) {
        if (slot == null) return null;
        StringBuilder current = slot.builder;
        int length = current == null ? slot.snapshot.length() : current.length();
        return length >= limit ? null : slot.appendUnit(current, code);
    }

    private NtsStringSlot appendUnit(StringBuilder current, double code) {
        (current == null ? startBuilder() : current).append((char) NtsRuntime.toUint16(code));
        snapshot = null;
        return this;
    }
}
