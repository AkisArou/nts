// A new array for each map, as `map` makes a new typed array.
final class Ref extends Bench.Work {
    private static final float[] FLOATS = new float[4096];
    private static final short[] SHORTS = new short[4096];
    static {
        for (int i = 0; i < 4096; i++) {
            FLOATS[i] = (float) (i * 0.25);
            SHORTS[i] = (short) (i * 7);
        }
    }
    static double work(int n) {
        n = (n & 3) + 8;
        double total = 0;
        for (int round = 0; round < n; round++) {
            float[] scaled = new float[FLOATS.length];
            for (int i = 0; i < scaled.length; i++) scaled[i] = (float) ((double) FLOATS[i] * 0.5 + round);
            short[] wrapped = new short[SHORTS.length];
            for (int i = 0; i < wrapped.length; i++) wrapped[i] = (short) (SHORTS[i] * 5 + round);
            double sum = 0;
            for (float x : scaled) sum += x;
            total += sum;
            int whole = 0;
            for (short x : wrapped) whole += x;
            total += whole;
        }
        return total;
    }
    private static volatile int seed = 0;
    @Override public double run() { return work(seed); }
}
