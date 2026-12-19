// Generated from a member-templates source by generate-members.ts. Do not edit.
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.NoSuchFileException;
import java.nio.file.Paths;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.atomic.AtomicInteger;
import nts.rt.NtsInbox;
import nts.rt.NtsRefusal;
import nts.rt.NtsResumable;

/**
 * Many producers, one consumer, and the two properties that matter:
 * every byte a producer wrote before posting is visible after receipt, and
 * every credit comes back exactly once however the work ended.
 */
public final class Stress {
    static int failures;

    static void fail(String what) {
        failures++;
        if (failures < 6) { System.out.println("FAILED: " + what); }
    }

    /**
     * How long a spin may run, in **its own CPU time**, after the event that
     * should end it before the spin counts as stuck.
     *
     * <p>A wall deadline cannot decide this: a starved thread loses seconds of
     * scheduling under load and looks stuck when it never ran. A thread that
     * is not scheduled accrues no CPU time, so load cannot reach this bound,
     * and a loop that is really stuck reaches it at once.
     */
    static final long STUCK_CPU_MILLIS = 2000;

    /**
     * One thread's CPU time, read from outside it.
     *
     * <p>From `/proc`, because this driver also runs on ART, which has no
     * `java.lang.management`. The thread names itself through
     * `/proc/thread-self` before it starts the work being bounded; anyone can
     * then read its `stat`. Every failure to read it is reported, never
     * treated as "not stuck".
     */
    static final class ThreadCpu {
        /** `sysconf(_SC_CLK_TCK)`: `USER_HZ`, 100 on every Linux ABI. */
        static final long MILLIS_PER_TICK = 10;
        final String stat;

        private ThreadCpu(String stat) { this.stat = stat; }

        /** The calling thread's. `/proc/thread-self` links to `<tgid>/task/<tid>`. */
        static ThreadCpu ofCurrentThread() throws IOException {
            String task = Files.readSymbolicLink(Paths.get("/proc/thread-self")).toString();
            if (!task.matches("[0-9]+/task/[0-9]+")) {
                throw new IOException("/proc/thread-self links to " + task + ", not <tgid>/task/<tid>");
            }
            ThreadCpu cpu = new ThreadCpu("/proc/" + task + "/stat");
            cpu.millis();
            return cpu;
        }

        /** Its CPU time so far, or -1 once the thread has exited. */
        long millis() throws IOException {
            String line;
            try { line = new String(Files.readAllBytes(Paths.get(stat)), "US-ASCII"); }
            catch (NoSuchFileException exited) { return -1; }
            return ticks(line) * MILLIS_PER_TICK;
        }

        /**
         * `utime + stime` from a `stat` line. The name field is parenthesised
         * and may itself hold spaces and parentheses, so fields are counted
         * from the last `)`.
         */
        static long ticks(String line) throws IOException {
            int close = line.lastIndexOf(')');
            String[] fields = close < 0 ? new String[0] : line.substring(close + 1).trim().split(" +");
            if (fields.length < 13) { throw new IOException("not a stat line: " + line); }
            try { return Long.parseLong(fields[11]) + Long.parseLong(fields[12]); }
            catch (NumberFormatException malformed) { throw new IOException("not a stat line: " + line); }
        }
    }

    /** The parser, against a name holding spaces and parentheses. */
    static void statParser() {
        try {
            long ticks = ThreadCpu.ticks(
                "4242 (a (b) ) c) R 1 4242 4242 0 -1 4194560 120 0 0 0 37 5 0 0 20 0 1 0 77 0 0");
            if (ticks != 42) { fail("the stat parser read " + ticks + " ticks of 42"); }
        } catch (IOException e) {
            fail("the stat parser refused a name with parentheses: " + e.getMessage());
        }
        try {
            ThreadCpu.ticks("4242 (truncated) R 1 2");
            fail("the stat parser accepted a truncated line");
        } catch (IOException expected) {
            // The point: a short read is a failure to measure, not zero CPU.
        }
    }

    /**
     * The publication property.
     *
     * <p>Each producer fills a private region of one shared array with a
     * pattern derived from its index, then posts. The consumer verifies every
     * byte. With the volatile link in place this always passes; **without it,
     * a weakly ordered machine can show the consumer a region still full of
     * zeros**, and that is the failure this exists to catch on a device. On
     * x86 it will pass either way, which is exactly why the plan requires it
     * to run on real ARM hardware rather than only here.
     */
    static void publication(int producers, int rounds, int region) throws Exception {
        final ThreadCpu self;
        try { self = ThreadCpu.ofCurrentThread(); }
        catch (IOException unreadable) {
            fail("cannot read the draining thread's CPU time, so its drain cannot be bounded: " + unreadable);
            return;
        }
        byte[] shared = new byte[producers * region];
        NtsInbox inbox = NtsInbox.withCapacity(producers * 2);
        AtomicInteger delivered = new AtomicInteger();
        AtomicInteger torn = new AtomicInteger();
        for (int round = 0; round < rounds; round++) {
            final int stamp = round + 1;
            CountDownLatch ready = new CountDownLatch(1);
            CountDownLatch done = new CountDownLatch(producers);
            java.util.List<Thread> threads = new java.util.ArrayList<Thread>();
            final java.util.concurrent.ConcurrentLinkedQueue<NtsInbox.Slot> posted =
                new java.util.concurrent.ConcurrentLinkedQueue<NtsInbox.Slot>();
            for (int p = 0; p < producers; p++) {
                final int who = p;
                Thread t = new Thread(new Runnable() {
                    @Override public void run() {
                        NtsInbox.Slot slot = NtsInbox.reserve(inbox);
                        if (slot == null) { done.countDown(); return; }
                        try { ready.await(); } catch (InterruptedException e) { Thread.currentThread().interrupt(); }
                        int base = who * region;
                        // Plain writes. Their visibility is the inbox's job.
                        for (int i = 0; i < region; i++) { shared[base + i] = (byte) (stamp + who + i); }
                        NtsInbox.post(slot, new NtsResumable() {
                            @Override public void ¢nts$resume() {
                                for (int i = 0; i < region; i++) {
                                    if (shared[base + i] != (byte) (stamp + who + i)) { torn.incrementAndGet(); return; }
                                }
                                delivered.incrementAndGet();
                            }
                        });
                        posted.add(slot);
                        done.countDown();
                    }
                });
                threads.add(t);
                t.start();
            }
            ready.countDown();
            done.await();
            // Drain until every producer's completion has been seen. A gap is
            // transient, not terminal, so this retries rather than spinning
            // inside the inbox. Every post finished before `done` opened, so
            // drains that see nothing for STUCK_CPU_MILLIS of this thread's
            // own CPU are a lost completion, however loaded the machine is.
            int seen = 0;
            long idleSince = -1;
            while (seen < producers) {
                int ran = NtsInbox.drain(inbox);
                seen += ran;
                if (ran != 0) { idleSince = -1; continue; }
                long now = self.millis();
                if (idleSince < 0) { idleSince = now; }
                else if (now - idleSince >= STUCK_CPU_MILLIS) { break; }
            }
            for (Thread t : threads) { t.join(); }
            if (seen != producers) {
                // A lost completion is terminal: later rounds would only spend
                // their bound again on the same defect.
                fail("round " + round + " delivered " + seen + " of " + producers);
                break;
            }
        }
        if (torn.get() != 0) { fail(torn.get() + " completions saw bytes written before the post"); }
        if (delivered.get() != producers * rounds) {
            fail("delivered " + delivered.get() + " of " + (producers * rounds));
        }
        if (NtsInbox.available(inbox) != NtsInbox.capacity(inbox)) {
            fail("credits leaked: " + NtsInbox.available(inbox) + " of " + NtsInbox.capacity(inbox));
        }
    }

    /** The ceiling is reached before the work exists, never after. */
    static void ceiling() {
        NtsInbox inbox = NtsInbox.withCapacity(3);
        NtsInbox.Slot a = NtsInbox.reserve(inbox);
        NtsInbox.Slot b = NtsInbox.reserve(inbox);
        NtsInbox.Slot c = NtsInbox.reserve(inbox);
        if (NtsInbox.reserve(inbox) != null) { fail("reserved past the ceiling"); }
        NtsInbox.abandon(a);
        if (NtsInbox.reserve(inbox) == null) { fail("an abandoned credit did not come back"); }
        NtsInbox.post(b, null);
        NtsInbox.drain(inbox);
        if (NtsInbox.reserve(inbox) == null) { fail("a delivered credit did not come back"); }
        NtsInbox.abandon(c);
    }

    /** Close drops what it cannot deliver and still returns every obligation. */
    static void closeReturnsEverything() {
        NtsInbox inbox = NtsInbox.withCapacity(8);
        for (int i = 0; i < 5; i++) { NtsInbox.post(NtsInbox.reserve(inbox), null); }
        NtsInbox.Slot held = NtsInbox.reserve(inbox);
        int dropped = NtsInbox.discard(inbox);
        if (dropped != 5) { fail("discard returned " + dropped + " of 5"); }
        NtsInbox.abandon(held);
        if (NtsInbox.available(inbox) != 8) {
            fail("after close, " + NtsInbox.available(inbox) + " of 8 credits");
        }
    }

    /** Returning a slot twice is a defect, not a silent double credit. */
    static void doubleReturnRefused() {
        NtsInbox inbox = NtsInbox.withCapacity(2);
        NtsInbox.Slot slot = NtsInbox.reserve(inbox);
        NtsInbox.abandon(slot);
        try {
            NtsInbox.abandon(slot);
            fail("a slot was returned twice without refusing");
        } catch (NtsRefusal expected) {
            // The point.
        }
        if (NtsInbox.available(inbox) != 2) { fail("a double return changed the credit count"); }
    }

    /**
     * The publication property, **observed failing** rather than only asserted.
     *
     * <p>I had this wrong for a long time and the record said so: that on x86
     * the keyword is unfalsifiable, because x86-TSO does not reorder stores
     * with stores. That is true of the *hardware* and it is not the whole of
     * what `volatile` does. It constrains the **compiler** as well, and C2 is
     * free to hoist a plain load out of a loop -- so a consumer that drains in
     * a loop can read the link once and spin on a register forever, having
     * never seen a post that happened.
     *
     * <p>Which is exactly the failure the publication edge exists to prevent,
     * and it is observable right here:
     *
     * <pre>
     *   volatile link:  drained 1 of 1
     *   plain link:     drained 0 of 1, still spinning after 2 s of its own CPU
     * </pre>
     *
     * <p>So one of the two manifestations is available on this machine after
     * all. The other is not: a weakly ordered machine can break this with the
     * compiler behaving perfectly, and only real ARM shows that. Two failure
     * modes, one keyword, and exactly one of them is testable here.
     *
     * <p>**And only on HotSpot.** Run under ART with the keyword removed, this
     * passes -- its JIT did not hoist the load in the window the test allows.
     * So the check discriminates on the desktop and not on the device, which is
     * the opposite of the usual direction and worth knowing before someone
     * reads a green device run as covering it. What the device does cover is
     * the declaration ratchet and the barrier that `tooling/android/barrier.sh`
     * reads out of the compiled code.
     *
     * <p>`drain` returns on the first null link, so the hoistable read is the
     * *caller's* loop rather than anything inside the queue -- which is why the
     * spin below is bare.
     *
     * <p>Bounded rather than open-ended: the failure being tested for is an
     * infinite loop, so the test must not be one. The bound is the spinning
     * thread's own CPU time, never the wall clock: under load a wall deadline
     * expires while the owner waits for a core, and reads a correct inbox as a
     * hoisted load. So does the warm-up: C2 compiles the spin after it has run,
     * not after time has passed.
     */
    static void publicationIsVisible() throws Exception {
        final NtsInbox inbox = NtsInbox.withCapacity(4);
        final NtsInbox.Slot slot = NtsInbox.reserve(inbox);
        if (slot == null) { fail("no credit for the visibility probe"); return; }
        // A plain array cell, and **no atomic anywhere in the spin**. The first
        // version of this used an `AtomicInteger` for the count, which is
        // itself a barrier -- so the loop could not be hoisted and the test
        // passed with the keyword removed. The instrument was preventing the
        // failure it was looking for, for the third time in this repository.
        final int[] seen = { 0 };
        final ThreadCpu[] ownerCpu = { null };
        final IOException[] unreadable = { null };
        final CountDownLatch named = new CountDownLatch(1);
        Thread owner = new Thread(new Runnable() {
            @Override public void run() {
                try { ownerCpu[0] = ThreadCpu.ofCurrentThread(); }
                catch (IOException e) { unreadable[0] = e; named.countDown(); return; }
                named.countDown();
                while (seen[0] == 0) { seen[0] = NtsInbox.drain(inbox); }
            }
        }, "owner");
        owner.setDaemon(true);
        owner.start();
        named.await();
        if (unreadable[0] != null) {
            NtsInbox.abandon(slot);
            fail("cannot read the owner's CPU time, so its spin cannot be bounded: " + unreadable[0]);
            return;
        }
        ThreadCpu cpu = ownerCpu[0];
        // Long enough for C2 to compile the spin: 400 ms of the spin itself.
        // The owner spins until the post below, so this ends once it has spun
        // 400 ms, or at once if it died (its CPU then reads -1).
        long started = cpu.millis();
        long spun = started;
        while (spun >= 0 && spun - started < 400 && owner.isAlive()) {
            Thread.sleep(10);
            spun = cpu.millis();
        }
        NtsInbox.post(slot, new NtsResumable() { @Override public void ¢nts$resume() { } });
        long posted = cpu.millis();
        boolean stuck = false;
        for (;;) {
            owner.join(10);              // how often to look, never a verdict
            if (!owner.isAlive()) { break; }
            long now;
            try { now = cpu.millis(); }
            catch (IOException e) {
                // The thread's `stat` goes away only after it has exited.
                if (!owner.isAlive()) { break; }
                throw e;
            }
            if (now < 0) { owner.join(); break; }
            if (now - posted >= STUCK_CPU_MILLIS) { stuck = true; break; }
        }
        if (stuck || seen[0] != 1) {
            fail("the owner drained " + seen[0] + " of 1 and "
                + (stuck ? "is still spinning after " + STUCK_CPU_MILLIS + " ms of its own CPU" : "stopped")
                + " -- a post that happened was never seen, which is the publication "
                + "edge failing through the compiler rather than the hardware");
        }
    }

    /**
     * The declaration that makes the publication property true, asserted where
     * the property itself cannot be.
     *
     * <p>The stress above passes on x86 whether or not the link is volatile,
     * because x86 does not reorder stores. So the behavioural test is only
     * meaningful on ARM — and the *declaration* is checkable everywhere. If
     * someone removes `volatile` as an optimization, this fails on the machine
     * they are sitting at rather than on a device six weeks later.
     *
     * <p>An untestable invariant with a testable cause is worth asserting at
     * the cause.
     */
    static void linkIsVolatile() throws Exception {
        java.lang.reflect.Field link = NtsInbox.Slot.class.getDeclaredField("next");
        if (!java.lang.reflect.Modifier.isVolatile(link.getModifiers())) {
            fail("NtsInbox.Slot.next is not volatile: the publication edge is gone");
        }
    }

    public static void main(String[] args) throws Exception {
        statParser();
        publicationIsVisible();
        linkIsVolatile();
        int producers = args.length > 0 ? Integer.parseInt(args[0]) : 16;
        int rounds = args.length > 1 ? Integer.parseInt(args[1]) : 200;
        publication(producers, rounds, 512);
        ceiling();
        closeReturnsEverything();
        doubleReturnRefused();
        System.out.printf("%d producers x %d rounds published, credits balanced, %d failures%n",
            producers, rounds, failures);
        if (failures != 0) { System.exit(1); }
    }
}
