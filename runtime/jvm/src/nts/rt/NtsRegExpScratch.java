package nts.rt;

import java.util.Arrays;

/** Per-search storage for saved continuations and their undoable slots. */
public final class NtsRegExpScratch {
    private final long[] slots;
    private long[] choices;
    private long[] changes;
    private int choiceTop;
    private int undoTop;

    public NtsRegExpScratch(int slotCount) {
        slots = slotCount == 0 ? null : new long[slotCount];
    }

    private static long pair(int high, int low) {
        return ((long) high << 32) | (low & 0xffffffffL);
    }

    private static int high(long value) {
        return (int) (value >>> 32);
    }

    private static long[] room(long[] values, int top) {
        if (values == null) {
            return new long[32];
        }
        return top == values.length ? Arrays.copyOf(values, values.length * 2) : values;
    }

    public void choice(int next, int at) {
        choices = room(choices, choiceTop);
        choices[choiceTop++] = pair(next, at);
        choices[choiceTop++] = undoTop;
    }

    /** Return a packed continuation and offset, or -1 when no choice remains. */
    public long backtrack() {
        if (choiceTop == 0) {
            return -1;
        }
        int saved = (int) choices[--choiceTop];
        while (undoTop != saved) {
            int slot = (int) changes[--undoTop];
            slots[slot] = changes[--undoTop];
        }
        return choices[--choiceTop];
    }

    private void save(int slot, long value) {
        if (choiceTop != 0) {
            changes = room(changes, undoTop);
            changes[undoTop++] = slots[slot];
            changes[undoTop++] = slot;
        }
        slots[slot] = value;
    }

    public void beginRepeat(int slot) {
        save(slot, 0);
    }

    public int repeat(int slot, int at, long min, long max, int body, int next, boolean greedy) {
        int count = high(slots[slot]);
        long seen = Integer.toUnsignedLong(count);
        if (seen >= max) {
            return next;
        }
        save(slot, pair(count, at));
        if (seen < min) {
            return body;
        }
        choice(greedy ? next : body, at);
        return greedy ? body : next;
    }

    public boolean advanceRepeat(int slot, int at, long min) {
        long prior = slots[slot];
        int count = high(prior);
        if (at == (int) prior && Integer.toUnsignedLong(count) >= min) {
            return false;
        }
        save(slot, pair(count == -1 ? count : count + 1, at));
        return true;
    }

    public void capture(int slot, int at, boolean opening) {
        save(slot, pair(opening ? at : high(slots[slot]), at));
    }

    public void clearCaptures(int first, int past) {
        for (int slot = first; slot < past; slot++) {
            save(slot, 0);
        }
    }

    private static boolean fits(String input, int at, int size, boolean unicode) {
        return size <= input.length() - at
            && (!unicode || !NtsRegExp.splitsPair(input, at + size));
    }

    public int backreference(int slot, String input, int at, boolean unicode) {
        long span = slots[slot];
        int start = high(span);
        int size = (int) span - start;
        if (size == 0) {
            return at;
        }
        return fits(input, at, size, unicode) && input.regionMatches(start, input, at, size)
            ? at + size : -1;
    }

    public int backreferenceFolded(int slot, String input, int at, boolean unicode, int[] folds) {
        long span = slots[slot];
        int from = high(span);
        int past = (int) span;
        int size = past - from;
        if (size == 0) {
            return at;
        }
        if (!fits(input, at, size, unicode)) {
            return -1;
        }
        int end = at + size;
        while (from < past && at < end) {
            int left = unicode ? input.codePointAt(from) : input.charAt(from);
            int right = unicode ? input.codePointAt(at) : input.charAt(at);
            if (left != right && canonical(left, unicode, folds) != canonical(right, unicode, folds)) {
                return -1;
            }
            from += Character.charCount(left);
            at += Character.charCount(right);
        }
        return from == past && at == end ? end : -1;
    }

    private static int canonical(int point, boolean unicode, int[] folds) {
        if (point < 0x80) {
            if (unicode && point >= 'A' && point <= 'Z') {
                return point + 32;
            }
            if (!unicode && point >= 'a' && point <= 'z') {
                return point - 32;
            }
            return point;
        }
        int lo = 0;
        int hi = folds.length / 4;
        while (lo < hi) {
            int mid = (lo + hi) >>> 1;
            int first = folds[mid * 4];
            if (point < first) {
                hi = mid;
            } else if (point > folds[mid * 4 + 1]) {
                lo = mid + 1;
            } else {
                return folds[mid * 4 + 2] == 1 || ((point - first) & 1) == 0
                    ? point + folds[mid * 4 + 3] : point;
            }
        }
        return point;
    }
}
