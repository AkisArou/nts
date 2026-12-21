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
 *   <li>{@code quiet}: the main thread announces its quiet phase and parks
 *       forever without starting any work or other program threads.
 * </ul>
 */
public final class HangGuard {
    static volatile long spins;

    static void spin() {
        while (true) {
            spins++;
        }
    }

    static void park() {
        while (true) { LockSupport.park(); }
    }

    public static void main(String[] args) throws InterruptedException {
        Thread other;
        switch (args[0]) {
            case "block":
                other = new Thread(HangGuard::park, "parked");
                break;
            case "spin":
                System.out.println("spinning");
                System.out.flush();
                spin();
                return;
            case "named":
                other = new Thread(HangGuard::spin, "C2 CompilerThread9");
                break;
            case "quiet":
                System.out.println("quiet: parking");
                System.out.flush();
                park();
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
