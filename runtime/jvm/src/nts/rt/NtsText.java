package nts.rt;

import java.util.Arrays;

/** Materializes unpublished string parts as one ordinary JVM string. */
public final class NtsText {
    private NtsText() {}

    /**
     * A private writer destination. Small output stays in its first builder.
     * Once it grows, retain whole large inputs and copy small writes into
     * bounded batches. Only the materializing read joins them.
     */
    public static final class Builder implements CharSequence {
        private static final int INLINE_LIMIT = 1 << 20;
        private static final int BATCH = 1 << 16;

        private StringBuilder pending;
        private String[] parts;
        private int[] ends;
        private int count;

        public Builder() {
            pending = new StringBuilder();
        }

        public Builder(String seed) {
            this();
            append(seed);
        }

        private int sealedLength() {
            return count == 0 ? 0 : ends[count - 1];
        }

        @Override public int length() {
            return sealedLength() + pending.length();
        }

        public Builder append(String part) {
            if (part.isEmpty()) {
                return this;
            }
            if (parts == null && part.length() <= INLINE_LIMIT - pending.length()) {
                pending.append(part);
            } else if (part.length() >= BATCH) {
                seal();
                retain(part);
            } else {
                if (part.length() > BATCH - pending.length()) {
                    seal();
                }
                pending.append(part);
            }
            return this;
        }

        public static Builder appendWithin(Builder out, String part, int limit) {
            if (out == null || part == null || part.length() > limit - out.length()) {
                return null;
            }
            return out.append(part);
        }

        void appendSpan(String part, int start, int end) {
            if (start == 0 && end == part.length()) {
                append(part);
                return;
            }
            if (parts == null && end - start <= INLINE_LIMIT - pending.length()) {
                pending.append(part, start, end);
                return;
            }
            while (start < end) {
                if (pending.length() >= BATCH) {
                    seal();
                }
                int next = start + Math.min(end - start, BATCH - pending.length());
                pending.append(part, start, next);
                start = next;
            }
        }

        StringBuilder shortWrite() {
            if (pending.length() >= (parts == null ? INLINE_LIMIT : BATCH)) {
                seal();
            }
            return pending;
        }

        private void seal() {
            if (pending.length() != 0) {
                retain(pending.toString());
                pending = new StringBuilder();
            }
        }

        private void retain(String part) {
            if (parts == null) {
                parts = new String[8];
                ends = new int[8];
            } else if (count == parts.length) {
                parts = Arrays.copyOf(parts, count * 2);
                ends = Arrays.copyOf(ends, count * 2);
            }
            int end = sealedLength() + part.length();
            parts[count] = part;
            ends[count++] = end;
        }

        @Override public char charAt(int index) {
            int sealed = sealedLength();
            if (index >= sealed) {
                return pending.charAt(index - sealed);
            }
            int part = Arrays.binarySearch(ends, 0, count, index + 1);
            if (part < 0) {
                part = ~part;
            }
            return parts[part].charAt(index - (part == 0 ? 0 : ends[part - 1]));
        }

        @Override public CharSequence subSequence(int start, int end) {
            return toString().substring(start, end);
        }

        @Override public String toString() {
            if (parts == null) {
                return pending.toString();
            }
            seal();
            if (count != 1) {
                String result = String.join("", Arrays.copyOf(parts, count));
                Arrays.fill(parts, 1, count, null);
                parts[0] = result;
                ends[0] = result.length();
                count = 1;
            }
            return parts[0];
        }
    }
}
