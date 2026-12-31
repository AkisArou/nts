// Generated from a member-templates source by generate-members.ts. Do not edit.
package nts.rt;

/**
 * Run a compiled program whole: its module initializer, then the event loop to
 * quiescence. {@code java -cp <out>:nts-runtime.jar nts.rt.NtsMain nts.gen.Program}.
 *
 * <p>Until this existed nothing on this lane could run a program as a program:
 * the emitted {@code Program} has {@code ¢nts$moduleInit()} and no {@code main},
 * and the differential drives exported functions. So every divergence that
 * only a whole program shows -- module-scope statements, an unhandled
 * rejection, what is printed between two callbacks -- was invisible here to
 * every instrument, not merely untested (2026-10-02).
 *
 * <p>The exits match the C lane's: an uncaught throw already ends the process
 * from compiled code ({@link NtsRuntime#uncaught}, status 1); a refusal
 * prints its own line -- C's text for that helper -- and exits with C's status
 * for it (134, C's {@code abort()}, unless the helper exits); a clean run exits 0,
 * and one that ends while a module still waits at a top-level {@code await} exits
 * 13, as node does.
 *
 * <p><b>A program with no module evaluation runs nothing and exits 0</b>, as
 * C's launcher does for one: a module that only declares things, or one whose
 * evaluation lowering dropped whole (NTS1003, on stderr when it was emitted).
 * Reflecting for the method anyway was a {@code NoSuchMethodException} and a
 * stack trace, which a runner reads as the JVM crashing rather than as the
 * refusal the emitter already reported.
 */
public final class NtsMain {
    private NtsMain() {}

    /** Set by the program's own initializer where a module of it can wait. */
    public static boolean modulesWait;

    public static void main(String[] args) throws Exception {
        if (args.length != 1) {
            System.err.println("usage: nts.rt.NtsMain <program class>, e.g. nts.gen.Program");
            System.exit(2);
        }
        Class<?> program = Class.forName(args[0]);
        try {
            if (!NtsEnv.evaluateModule(program)) {
                System.exit(0);
                return;
            }
            NtsEnv.drain(NtsEnv.current());
            if (modulesWait
                    && (Boolean) program.getMethod("¢nts$modulesUnsettled").invoke(null)) {
                System.out.flush();
                System.err.flush();
                System.exit(13);
            }
        } catch (Throwable raised) {
            report(raised);
        }
        System.out.flush();
        System.exit(0);
    }

    private static void report(Throwable cause) throws Exception {
        if (!(cause instanceof NtsRefusal)) {
            if (cause instanceof Exception) { throw (Exception) cause; }
            throw (Error) cause;
        }
        // The refusal's own line and status are C's (see NtsRefusal). This used to rewrite every refusal to
        // `nts: refused at run time: ` and 134, so a legitimate decline -- `nts: refused: index 1 is outside
        // [0, 1)` on C -- read here as the missing-feature abort.
        System.out.flush();
        System.err.println(cause.getMessage());
        System.err.flush();
        System.exit(((NtsRefusal) cause).status);
    }
}
