import nts.rt.NtsEnv;
import nts.rt.NtsPromise;
import nts.rt.NtsValue;

/** Adapts a promised JVM workload to one completed operation in Bench. */
final class BenchPromise {
    private BenchPromise() {}

    static double settle(NtsPromise promise) {
        if (!NtsEnv.join(promise)) {
            throw new IllegalStateException(
                "nts-bench: the workload's promise is still pending, and the loop has no registered work left");
        }
        if (NtsPromise.isRejected(promise)) {
            throw new IllegalStateException("nts-bench: the workload's promise was rejected");
        }
        NtsValue value = NtsPromise.value(promise);
        if (value.tag != NtsValue.NUMBER) {
            throw new IllegalStateException(
                "nts-bench: the workload's promise fulfilled with a value that is not a number");
        }
        return value.num;
    }
}
