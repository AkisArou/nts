// The benchmark implementation comes from the pinned AWFY Java classpath.
final class Ref extends Bench.Work {
    private static volatile double iterations = 1200;

    @Override public double run() {
        return new DeltaBlue().innerBenchmarkLoop((int) iterations) ? 1 : 0;
    }
}
