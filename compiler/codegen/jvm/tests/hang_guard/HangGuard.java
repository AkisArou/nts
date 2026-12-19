import java.lang.management.ManagementFactory;
import java.lang.management.ThreadMXBean;
import java.util.concurrent.locks.LockSupport;

/**
 * A JVM that blocks, spins, or spins under a HotSpot service thread's name,
 * for the hang guard's tests (`hang_guard.rs`). It never ends on its own.
 *
 * <ul>
 *   <li>{@code block}: the main thread joins a thread parked forever, so
 *       every thread of the program sleeps.
 *   <li>{@code spin}: the main thread spins.
 *   <li>{@code named}: a thread named as HotSpot names a JIT compiler spins,
 *       and the main thread joins it.
 *   <li>{@code brief}: every two seconds, a thread spins for 15 ms of its own
 *       CPU and exits while the main thread waits for it, {@link #ROUNDS}
 *       times; then the program exits.
 *   <li>{@code quiet}: the same, with the spin removed.
 * </ul>
 */
public final class HangGuard {
    static volatile long spins;

    /** How many short-lived threads {@code brief} and {@code quiet} start. */
    static final int ROUNDS = 15;

    static void spin() {
        while (true) {
            spins++;
        }
    }

    /** Short-lived threads, each spinning 15 ms of its own CPU or not at all. */
    static void rounds(boolean spinning) throws InterruptedException {
        ThreadMXBean cpu = ManagementFactory.getThreadMXBean();
        // Loaded and run once here, so no round pays for it.
        cpu.getCurrentThreadCpuTime();
        System.out.println(spinning ? "brief" : "quiet");
        System.out.flush();
        for (int round = 0; round < ROUNDS; round++) {
            Thread.sleep(2000);
            Thread brief = new Thread(() -> {
                long until = cpu.getCurrentThreadCpuTime() + 15_000_000L;
                while (spinning && cpu.getCurrentThreadCpuTime() < until) {
                    spins++;
                }
            }, "brief");
            brief.start();
            brief.join();
        }
    }

    public static void main(String[] args) throws InterruptedException {
        Thread other;
        switch (args[0]) {
            case "block":
                other = new Thread(() -> {
                    while (true) {
                        LockSupport.park();
                    }
                }, "parked");
                break;
            case "spin":
                System.out.println("spinning");
                System.out.flush();
                spin();
                return;
            case "named":
                other = new Thread(HangGuard::spin, "C2 CompilerThread9");
                break;
            case "brief":
            case "quiet":
                rounds(args[0].equals("brief"));
                return;
            default:
                throw new IllegalArgumentException(args[0]);
        }
        other.setDaemon(true);
        other.start();
        System.out.println(args[0]);
        System.out.flush();
        other.join();
    }
}
