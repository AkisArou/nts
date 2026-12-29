// `Arrays.sort` of a fresh copy. Java has no unsigned int, so the words sort
// with the sign bit flipped.
import java.util.Arrays;
final class Ref extends Bench.Work {
    private static final int[] INTS = new int[4096];
    private static final int[] WORDS = new int[4096];
    private static final double[] DOUBLES = new double[4096];
    static {
        int state = 1;
        for (int i = 0; i < 4096; i++) {
            state = state * 1103515245 + 12345;
            INTS[i] = state;
            WORDS[i] = state;
            DOUBLES[i] = state / 1024.0;
        }
    }
    static double work(int n) {
        n = (n & 3) + 2;
        double total = 0;
        for (int round = 0; round < n; round++) {
            int[] ints = INTS.clone();
            Arrays.sort(ints);
            int[] words = WORDS.clone();
            for (int i = 0; i < words.length; i++) words[i] ^= Integer.MIN_VALUE;
            Arrays.sort(words);
            for (int i = 0; i < words.length; i++) words[i] ^= Integer.MIN_VALUE;
            double[] doubles = DOUBLES.clone();
            Arrays.sort(doubles);
            for (int i = round; i < 4096; i += 64)
                total += (double) ints[i] + (words[i] & 0xFFFFFFFFL) + doubles[i];
        }
        return total;
    }
    private static volatile int seed = 0;
    @Override public double run() { return work(seed); }
}
