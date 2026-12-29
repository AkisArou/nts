package nts.rt;

/** JSON quoting for the shared typed writer. */
public final class NtsJsonQuote {
    private static final String HEX = "0123456789abcdef";

    private NtsJsonQuote() {}

    public static StringBuilder appendWithin(StringBuilder out, String value, int limit) {
        if (out == null) {
            return null;
        }
        int room = limit - out.length();
        int size = value.length();
        if (size > room - 2) {
            return null;
        }
        int first = firstEscape(value, 0);
        if (first == size) {
            return out.append('"').append(value).append('"');
        }
        if (5L * (size - first) + size + 2 > room && quotedLength(value, first, room) < 0) {
            return null;
        }
        return appendEscaped(out, value, first);
    }

    /** A writer whose input is still an immutable string. */
    public static String concatWithin(String out, String value, int limit) {
        if (out == null || value.length() > limit - out.length() - 2) {
            return null;
        }
        int first = firstEscape(value, 0);
        if (first == value.length()) {
            return String.join("", out, "\"", value, "\"");
        }
        int size = quotedLength(value, first, limit - out.length());
        if (size < 0) {
            return null;
        }
        return appendEscaped(new StringBuilder(out.length() + size).append(out), value, first).toString();
    }

    public static NtsText.Builder appendWithin(NtsText.Builder out, String value, int limit) {
        if (out == null) {
            return null;
        }
        int room = limit - out.length();
        int size = value.length();
        if (size > room - 2) {
            return null;
        }
        int first = firstEscape(value, 0);
        if (first == size) {
            return out.append("\"").append(value).append("\"");
        }
        if (5L * (size - first) + size + 2 > room && quotedLength(value, first, room) < 0) {
            return null;
        }
        out.shortWrite().append('"');
        int plain = 0;
        for (int at = first; at < size; at = firstEscape(value, plain)) {
            out.appendSpan(value, plain, at);
            appendEscape(out.shortWrite(), value.charAt(at));
            plain = at + 1;
        }
        out.appendSpan(value, plain, size);
        out.shortWrite().append('"');
        return out;
    }

    private static int firstEscape(String value, int position) {
        int size = value.length();
        for (int at = position; at < size; at++) {
            char unit = value.charAt(at);
            if (unit < ' ' || unit == '"' || unit == '\\') {
                return at;
            }
            if (Character.isSurrogate(unit)) {
                if (!Character.isHighSurrogate(unit) || at + 1 == size
                        || !Character.isLowSurrogate(value.charAt(at + 1))) {
                    return at;
                }
                at++;
            }
        }
        return size;
    }

    private static int quotedLength(String value, int first, int room) {
        int size = value.length();
        int remaining = room - size - 2;
        for (int at = first; at < size; at = firstEscape(value, at + 1)) {
            remaining -= shortEscape(value.charAt(at)) == 0 ? 5 : 1;
            if (remaining < 0) {
                return -1;
            }
        }
        return room - remaining;
    }

    private static StringBuilder appendEscaped(StringBuilder out, String value, int first) {
        out.append('"');
        int plain = 0;
        int size = value.length();
        for (int at = first; at < size; at = firstEscape(value, plain)) {
            out.append(value, plain, at);
            appendEscape(out, value.charAt(at));
            plain = at + 1;
        }
        return out.append(value, plain, size).append('"');
    }

    private static void appendEscape(StringBuilder out, char unit) {
        char escaped = shortEscape(unit);
        out.append('\\');
        if (escaped != 0) {
            out.append(escaped);
        } else {
            out.append('u')
                    .append(HEX.charAt(unit >>> 12))
                    .append(HEX.charAt((unit >>> 8) & 15))
                    .append(HEX.charAt((unit >>> 4) & 15))
                    .append(HEX.charAt(unit & 15));
        }
    }

    private static char shortEscape(char unit) {
        switch (unit) {
            case '"': return '"';
            case '\\': return '\\';
            case '\b': return 'b';
            case '\t': return 't';
            case '\n': return 'n';
            case '\f': return 'f';
            case '\r': return 'r';
            default: return 0;
        }
    }
}
