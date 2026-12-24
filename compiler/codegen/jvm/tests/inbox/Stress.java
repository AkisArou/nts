// Generated from a member-templates source by generate-members.ts. Do not edit.
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Paths;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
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
     * then read its `stat` while the thread stays alive. A descriptor opened
     * before exit can still fail with ESRCH when read after exit.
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

        /** Its CPU time so far. The caller keeps the thread alive. */
        long millis() throws IOException {
            return ticks(new String(Files.readAllBytes(Paths.get(stat)), "US-ASCII")) * MILLIS_PER_TICK;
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
        byte[] shared = new byte[producers * region];
        NtsInbox inbox = NtsInbox.withCapacity(producers * 2);
        AtomicInteger delivered = new AtomicInteger();
        AtomicInteger torn = new AtomicInteger();
        for (int round = 0; round < rounds; round++) {
            final int stamp = round + 1;
            CountDownLatch ready = new CountDownLatch(1);
            CountDownLatch done = new CountDownLatch(producers);
            java.util.List<Thread> threads = new java.util.ArrayList<Thread>();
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
                        done.countDown();
                    }
                });
                threads.add(t);
                t.start();
            }
            ready.countDown();
            done.await();
            // Every post finished before done opened. A gap now means a
            // missing completion, rather than a producer still linking it.
            int seen = NtsInbox.drain(inbox);
            for (Thread t : threads) { t.join(); }
            if (seen != producers) {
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
     * Exercise a consumer that is already spinning when a producer posts.
     *
     * <p>`drain` returns on the first null link. Keeping the caller's loop
     * bare lets a JIT hoist that read if the link is plain. A JIT may still
     * reload a plain link, so `linkIsVolatile` separately checks the required
     * declaration. Both the warm-up and the spin bound count the owner's CPU.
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
        final CountDownLatch finished = new CountDownLatch(1);
        final CountDownLatch release = new CountDownLatch(1);
        Thread owner = new Thread(new Runnable() {
            @Override public void run() {
                try { ownerCpu[0] = ThreadCpu.ofCurrentThread(); }
                catch (IOException e) { unreadable[0] = e; named.countDown(); return; }
                named.countDown();
                while (seen[0] == 0) { seen[0] = NtsInbox.drain(inbox); }
                // Publish the result and retain the task through the last
                // CPU sample, even if the post finished before it started.
                finished.countDown();
                try { release.await(); }
                catch (InterruptedException e) { Thread.currentThread().interrupt(); }
            }
        }, "owner");
        owner.setDaemon(true);
        owner.start();
        try {
            named.await();
            if (unreadable[0] != null) {
                NtsInbox.abandon(slot);
                fail("cannot read the owner's CPU time, so its spin cannot be bounded: " + unreadable[0]);
                return;
            }
            ThreadCpu cpu = ownerCpu[0];
            // Warm up the bare spin on its own CPU before giving it the post.
            long started = cpu.millis();
            while (cpu.millis() - started < 400) { Thread.sleep(10); }
            NtsInbox.post(slot, new NtsResumable() { @Override public void ¢nts$resume() { } });
            long posted = cpu.millis();
            while (!finished.await(10, TimeUnit.MILLISECONDS)) {
                if (cpu.millis() - posted >= STUCK_CPU_MILLIS) {
                    fail("the owner is still spinning after " + STUCK_CPU_MILLIS
                        + " ms of its own CPU without seeing a post that happened");
                    return;
                }
            }
            // Exercise a procfs sample after the drain, once the owner has
            // parked on release. The finished latch alone allows it to exit.
            Thread.State state = owner.getState();
            while (state != Thread.State.WAITING && state != Thread.State.TERMINATED) {
                Thread.sleep(1);
                state = owner.getState();
            }
            if (state == Thread.State.TERMINATED) {
                fail("the owner exited before its final CPU sample");
            } else if (cpu.millis() < posted) {
                fail("the owner's CPU time went backwards after the post");
            }
            if (seen[0] != 1) { fail("the owner drained " + seen[0] + " of 1"); }
        } finally {
            release.countDown();
        }
        owner.join();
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
