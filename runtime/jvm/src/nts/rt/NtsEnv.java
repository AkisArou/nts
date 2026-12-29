// Generated from a member-templates source by generate-members.ts. Do not edit.
package nts.rt;

import java.util.ArrayDeque;
import java.util.Arrays;
import java.util.concurrent.locks.LockSupport;

/**
 * One execution environment: its queues, timers, clock, external liveness and
 * close state.
 *
 * <h2>Why this is an object and `NtsLoop` was not</h2>
 *
 * `NtsLoop` held every one of these in a static, which is the assumption that a
 * process has exactly one environment. That is true today and is false the
 * moment a Worker exists or an embedder runs two runtimes — and on Android an
 * embedder is the normal case. `runtime/c` had the identical shape, in the same
 * place, for the same reason: two symptoms of one missing seam rather than a
 * JVM quirk.
 *
 * <h2>What is atomic and what is not, and why that is a decision</h2>
 *
 * Exactly one lane mutates ordinary environment state. Queues, the timer heap,
 * the depth counter and the liveness count are therefore **plain fields with
 * plain arithmetic** — no atomics, no locks, no volatile. That is not an
 * oversight to fix later; it is what the one-owner-lane rule buys, and making
 * them atomic would pay for a guarantee already held.
 *
 * <p>The exception is the {@linkplain NtsInbox inbox}, which foreign threads
 * write to and which is atomic precisely because it is the only thing they may
 * touch. Everything crossing the boundary crosses there.
 *
 * <h2>Virtual and monotonic time are modes, not an implementation detail</h2>
 *
 * The differential is deterministic against node **because** virtual time
 * advances by jumping to the earliest due timer: no wall clock, no scheduler,
 * the same interleaving every run. Real network I/O cannot work that way. So an
 * environment picks its clock at construction and every test states which kind
 * it is — oracle tests on virtual time, liveness tests on monotonic. An
 * environment that silently advanced virtual time on a network event would make
 * the oracle non-deterministic without anyone choosing to give that up.
 */
public final class NtsEnv {
    /** Deterministic: time is what the earliest timer says it is. */
    public static final double VIRTUAL = 0.0;
    /** Real: time is `System.nanoTime`, and the lane waits rather than jumps. */
    public static final double MONOTONIC = 1.0;

    /**
     * The environment the calling lane is inside.
     *
     * <p>A `ThreadLocal` because the alternative — a hidden parameter on every
     * generated method — is a backend calling convention that has to be
     * measured before it is chosen, and the contract leaves the mechanism to
     * the provider for exactly that reason. This is the facade the plan
     * sanctions; it is read at lane entry, not per operation.
     */
    private static final ThreadLocal<NtsEnv> CURRENT = new ThreadLocal<NtsEnv>();

    /**
     * The environment a lane gets when nobody made one.
     *
     * <p>Created on first use rather than at host installation, because
     * allocation, promises and top-level code all run before any host exists:
     * an environment that came into being with the host would have nothing for
     * top-level code to allocate into. `runtime/c` reaches the same conclusion
     * from its own four host-guarded entry points. Environment first, host into
     * it.
     */

    private static final class Timer {
        double due;
        long seq;
        final double id;
        final NtsCallback callback;
        final boolean repeating;
        final double interval;
        int heapIndex;
        Timer(double due, long seq, double id, NtsCallback callback, boolean repeating, double interval) {
            this.due = due;
            this.seq = seq;
            this.id = id;
            this.callback = callback;
            this.repeating = repeating;
            this.interval = interval;
        }
    }

    private static final Timer[] EMPTY_TIMERS = new Timer[0];
    /** Enough outstanding operations for any real client; see `NtsInbox`. */
    private static final int DEFAULT_INBOX = 1024;

    // ArrayDeque stores references without allocating a node per enqueue.
    private final ArrayDeque<NtsResumable> microtasks = new ArrayDeque<NtsResumable>();
    private final ArrayDeque<NtsResumable> ticks = new ArrayDeque<NtsResumable>();
    /** The candidate list's first length, `runtime/c`'s. */
    static final int REJECTED_ROOM = 32;
    /**
     * Promises rejected with nothing listening, oldest first, reported after
     * the turn; see {@link #checkpoint}. One that gets a handler before then
     * leaves when the array fills: see {@link #dropHandledRejections}.
     */
    NtsPromise[] rejected = new NtsPromise[REJECTED_ROOM];
    int rejectedCount;
    private boolean checkpointing;
    private boolean joining;
    private int depth;

    private Timer[] heap = EMPTY_TIMERS;
    /** Open addressing by numeric timer id: no `Double` keys or HashMap nodes. */
    private Timer[] byId = EMPTY_TIMERS;
    private int size;
    private int idThreshold;
    private double now;
    private long sequence;
    private double timerPhaseDue;
    private long timerPhaseSequenceLimit;
    private double nextId = 1.0;
    private double nodeTimer;
    private boolean nodeTimerReferenced;

    private final boolean monotonic;
    private final long origin;
    private final NtsInbox inbox;
    /** External work launched and not yet delivered, cancelled or dropped. */
    private int outstanding;
    private boolean closed;
    /**
     * The Web-platform runtime this environment holds, or `null`.
     *
     * <p>A slot on the *environment* and not a static, which is the whole point
     * of it: a module-level `let` in shared TypeScript would be shared by every
     * environment in the process, and that works perfectly until the second one
     * exists. The object is one the program declared, so nothing here can name
     * its class -- it is held as an `Object` and the call site casts, the same
     * arrangement `nts_promise_reference` has.
     */
    private Object platform;

    private NtsEnv(boolean monotonic, int inboxCapacity) {
        this.monotonic = monotonic;
        this.origin = monotonic ? System.nanoTime() : 0L;
        this.inbox = NtsInbox.withCapacity(inboxCapacity);
    }

    public static NtsEnv create(double timeMode) { return create(timeMode, DEFAULT_INBOX); }

    public static NtsEnv create(double timeMode, double inboxCapacity) {
        return new NtsEnv(timeMode == MONOTONIC, (int) inboxCapacity);
    }

    /**
     * The default environment, created once and safely published.
     *
     * <p>Initialization-on-demand. The JVM initializes a class exactly once,
     * under a lock it holds itself, and every thread that reads `ONE`
     * afterwards is guaranteed to see a fully constructed object -- with no
     * synchronization on the read path once that has happened.
     *
     * <p>What this replaces was `if (fallback == null) { fallback = new
     * NtsEnv(...); }` on a plain static, which is the textbook unsafe lazy
     * singleton and was not theoretical here: **64 threads racing `current()`
     * produced 56 to 62 distinct environments**, near enough one each. A
     * completion submitted on one and drained from another goes to an inbox
     * nobody is reading. The publication hazard is the other half and is the
     * one that needs ARM to observe: a thread can see a non-null reference to
     * an object whose fields are not written yet.
     */
    private static final class Default {
        static final NtsEnv ONE = new NtsEnv(false, DEFAULT_INBOX);
    }

    /**
     * The environment this lane is inside, or the default if it entered none.
     *
     * <p>There is exactly one default, and the **first** lane to reach it owns
     * it. A second lane is refused by name rather than given a share: `post`
     * wakes the inbox's owner, so two lanes on one inbox means one of them
     * parks in `drain` holding work it will never be told about -- a liveness
     * failure that looks like a hang and points nowhere.
     *
     * <p>`runtime/c` has the same singular default: `nts_environment_current`
     * is documented as "never null: a program that never asks for one still has
     * exactly one". What is JVM-specific is that a lane must be named, because
     * the wake is `LockSupport.unpark` on a `Thread`.
     */
    /**
     * The environment installed on this thread, or {@code null}, claiming
     * nothing.
     *
     * <p>{@link #current} cannot answer this question: it *claims* the default
     * for the first lane that asks and throws for any second one, which is
     * right for a lane entering the runtime and wrong for code asking which
     * thread it is on. A generated bridge asks exactly that, on a thread that
     * may be a framework's, and must get an answer rather than an exception.
     *
     * <p>**Null here means "not a lane", not "no environment".** A lane has
     * this set as a side effect of its first {@link #current} -- including the
     * one a closure's crossing makes, which is why a bridge comparing this
     * against the environment its closure captured is comparing two things that
     * are both set by the time either matters.
     */
    public static NtsEnv installed() {
        return CURRENT.get();
    }

    public static NtsEnv current() {
        NtsEnv here = CURRENT.get();
        if (here != null) { return here; }
        NtsEnv one = Default.ONE;
        if (!NtsInbox.claim(one.inbox, Thread.currentThread())) {
            throw new NtsRefusal(
                "the default environment belongs to another lane -- enter one with "
                    + "enterEnv on this thread before calling into the runtime from it");
        }
        CURRENT.set(one);
        return one;
    }

    /**
     * Make this environment current for the calling lane and claim the lane.
     *
     * <p>Returns what was current, for {@link #leaveEnv} to restore. Scoped
     * rather than set-once, so a host that runs two environments on one thread
     * cannot leave the second one installed.
     */
    public static NtsEnv enterEnv(NtsEnv env) {
        NtsEnv previous = CURRENT.get();
        NtsInbox.ownedBy(env.inbox, Thread.currentThread());
        CURRENT.set(env);
        return previous;
    }

    /**
     * Restore what {@link #enterEnv} displaced, and stop being the wake target.
     *
     * <p>Clearing matters more than restoring: a `ThreadLocal` still holding a
     * closed environment keeps it, its queues and every callback it retains
     * alive for the whole life of the thread. That is the classic Android leak
     * and it is why the contract says scoped state is cleared on leave.
     */
    public static void leaveEnv(NtsEnv env, NtsEnv previous) {
        if (previous == env) { NtsInbox.requireConsumer(env.inbox); }
        else { NtsInbox.ownedBy(env.inbox, null); }
        if (previous == null) { CURRENT.remove(); } else { CURRENT.set(previous); }
    }

    public static boolean isMonotonic(NtsEnv env) { return env.monotonic; }
    public static NtsInbox inbox(NtsEnv env) { return env.inbox; }
    public static boolean isClosed(NtsEnv env) { return env.closed; }
    public static double outstanding(NtsEnv env) { return env.outstanding; }

    /** Milliseconds since this environment's origin. */
    public static double now(NtsEnv env) {
        if (!env.monotonic) { return env.now; }
        return (System.nanoTime() - env.origin) / 1_000_000.0;
    }

    // --- external work ------------------------------------------------------

    /**
     * Take a completion credit and count one unit of liveness, or refuse.
     *
     * <p>Both obligations are taken **before** the platform work exists, which
     * is the only point at which backpressure can be applied without either
     * blocking a lane or dropping a completion already counted. A null answer
     * means the caller must reject or delay rather than launch.
     */
    public static NtsInbox.Slot launch(NtsEnv env) {
        if (env.closed) { throw new NtsRefusal("launching external work on a closed environment"); }
        NtsInbox.Slot slot = NtsInbox.reserve(env.inbox);
        if (slot != null) { env.outstanding++; }
        return slot;
    }

    /**
     * Return a launch's obligations without delivering it: cancellation, or a
     * platform call that failed before it could complete.
     */
    public static void cancel(NtsEnv env, NtsInbox.Slot slot) {
        NtsInbox.abandon(slot);
        env.outstanding--;
    }

    /** Run every completion published so far. Owner lane only. */
    public static double deliver(NtsEnv env) {
        int ran = NtsInbox.drain(env.inbox);
        env.outstanding -= ran;
        if (ran > 0) {
            env.timerPhaseSequenceLimit = 0;
            checkpoint(env);
        }
        return ran;
    }

    // --- timers -------------------------------------------------------------

    static double delay(double milliseconds) {
        if (!(milliseconds > 0.0)) { return 0.0; }
        return milliseconds > 9007199254740991.0 ? 9007199254740991.0 : Math.floor(milliseconds);
    }

    /**
     * The delay {@code setTimeout} and {@code setInterval} ask for, by node's
     * rule: one millisecond for anything under it, NaN included, and for
     * anything past 2^31 - 1.
     */
    static double timeoutDelay(double milliseconds) {
        return milliseconds >= 1.0 && milliseconds <= 2147483647.0 ? milliseconds : 1.0;
    }

    public static double postDelayed(NtsEnv env, NtsCallback callback, double ms, boolean repeating) {
        if (env.nextId > 9007199254740991.0) { throw new NtsRefusal("timer id space exhausted"); }
        if (env.size == env.heap.length) {
            env.heap = Arrays.copyOf(env.heap, NtsArrays.growCapacity(env.heap.length, env.size + 1));
        }
        if (env.size >= env.idThreshold) { env.growIdIndex(); }
        double wait = delay(ms);
        double id = env.nextId++;
        Timer timer = new Timer(now(env) + wait, env.sequence++, id, callback, repeating, wait);
        int bucket = idHash(id) & (env.byId.length - 1);
        while (env.byId[bucket] != null) { bucket = (bucket + 1) & (env.byId.length - 1); }
        env.byId[bucket] = timer;
        env.siftUp(env.size++, timer);
        return id;
    }

    public static void cancelDelayed(NtsEnv env, double id) {
        int bucket = env.findId(id);
        if (bucket < 0) { return; }
        Timer timer = env.byId[bucket];
        env.removeId(bucket);
        env.removeHeap(timer.heapIndex);
    }

    /** One host timer drives the source provider's duration queues. */
    public static void armNodeTimer(NtsNumberCallback drain, double slot, double delay,
                                    boolean referenced) {
        NtsEnv env = current();
        disarmNodeTimer();
        env.nodeTimerReferenced = referenced;
        env.nodeTimer = postDelayed(env, new TimerDrain(env, drain), delay, false);
    }

    private static final class TimerDrain implements NtsCallback {
        private final NtsEnv env;
        private final NtsNumberCallback drain;

        TimerDrain(NtsEnv env, NtsNumberCallback drain) {
            this.env = env;
            this.drain = drain;
        }

        @Override
        public void call() {
            env.nodeTimer = 0;
            drain.call(now(env));
        }
    }

    public static void disarmNodeTimer() {
        NtsEnv env = current();
        if (env.nodeTimer != 0) {
            cancelDelayed(env, env.nodeTimer);
            env.nodeTimer = 0;
        }
    }

    public static void referNodeTimer(boolean referenced) {
        current().nodeTimerReferenced = referenced;
    }

    public static double nodeTimerNow() { return now(current()); }

    public static void nodeTimerCheckpoint() { checkpoint(current()); }

    private boolean hasTimerWork() {
        return size != 0 && (nodeTimer == 0 || nodeTimerReferenced || size > 1 || outstanding > 0);
    }

    private static int idHash(double id) {
        long x = (long) id;
        int h = (int) (x ^ (x >>> 32));
        h ^= h >>> 16;
        h *= 0x7feb352d;
        h ^= h >>> 15;
        return h;
    }

    private int findId(double id) {
        if (size == 0 || !(id >= 1.0) || id > 9007199254740991.0 || id != (long) id) { return -1; }
        int mask = byId.length - 1;
        int p = idHash(id) & mask;
        for (;;) {
            Timer timer = byId[p];
            if (timer == null) { return -1; }
            if (timer.id == id) { return p; }
            p = (p + 1) & mask;
        }
    }

    private void growIdIndex() {
        if (byId.length >= (1 << 30)) { throw new OutOfMemoryError("timer index capacity exhausted"); }
        int capacity = byId.length == 0 ? 16 : byId.length << 1;
        Timer[] replacement = new Timer[capacity];
        int mask = capacity - 1;
        for (int i = 0; i < size; i++) {
            Timer timer = heap[i];
            int p = idHash(timer.id) & mask;
            while (replacement[p] != null) { p = (p + 1) & mask; }
            replacement[p] = timer;
        }
        byId = replacement;
        idThreshold = capacity - (capacity >>> 2);
    }

    private void removeId(int hole) {
        int mask = byId.length - 1;
        int scan = (hole + 1) & mask;
        Timer timer;
        while ((timer = byId[scan]) != null) {
            int home = idHash(timer.id) & mask;
            if (((scan - home) & mask) >= ((scan - hole) & mask)) {
                byId[hole] = timer;
                hole = scan;
            }
            scan = (scan + 1) & mask;
        }
        byId[hole] = null;
    }

    private static boolean before(Timer a, Timer b) {
        return a.due < b.due || (a.due == b.due && a.seq < b.seq);
    }

    private void siftUp(int at, Timer timer) {
        while (at > 0) {
            int parent = (at - 1) >>> 1;
            Timer above = heap[parent];
            if (!before(timer, above)) { break; }
            heap[at] = above;
            above.heapIndex = at;
            at = parent;
        }
        heap[at] = timer;
        timer.heapIndex = at;
    }

    private void siftDown(int at, Timer timer) {
        int half = size >>> 1;
        while (at < half) {
            int child = (at << 1) + 1;
            if (child + 1 < size && before(heap[child + 1], heap[child])) { child++; }
            Timer below = heap[child];
            if (!before(below, timer)) { break; }
            heap[at] = below;
            below.heapIndex = at;
            at = child;
        }
        heap[at] = timer;
        timer.heapIndex = at;
    }

    private void removeHeap(int at) {
        Timer removed = heap[at];
        int last = --size;
        Timer moved = heap[last];
        heap[last] = null;
        removed.heapIndex = -1;
        if (at < last) {
            if (at > 0 && before(moved, heap[(at - 1) >>> 1])) { siftUp(at, moved); }
            else { siftDown(at, moved); }
        }
    }

    /**
     * Fire the earliest timer, or report that there is none.
     *
     * <p>In virtual time the clock **jumps** to the due moment: that is what
     * makes a run reproducible. In monotonic time it cannot, so the caller
     * waits instead -- see {@link #waitUntilDue}.
     */
    private boolean fireEarliest() {
        if (!hasTimerWork()) { return false; }
        Timer timer = heap[0];
        if (!inTimerPhase(timer)) {
            double due = now(this);
            if (timer.due > due) {
                if (monotonic) { return false; }
                now = due = timer.due;
            }
            // Snapshot before invoking any callback. Timers armed by this
            // phase wait for a later one, even at the same clock reading.
            timerPhaseDue = due;
            timerPhaseSequenceLimit = sequence;
        }
        fireTimer(timer);
        return true;
    }

    private boolean inTimerPhase(Timer timer) {
        return timer.due <= timerPhaseDue && timer.seq < timerPhaseSequenceLimit;
    }

    private void fireTimer(Timer timer) {
        if (timer.repeating) {
            // Re-arm before the callback, so `clearInterval` inside it cancels
            // the next occurrence. The same Timer is reused rather than
            // reallocated -- and a repeating handle holds its callback for the
            // handle's lifetime, which is what the completion contract means by
            // one liveness unit per handle rather than per notification.
            timer.due = now(this) + timer.interval;
            timer.seq = sequence++;
            siftDown(0, timer);
        } else {
            removeId(findId(timer.id));
            removeHeap(0);
        }
        timer.callback.call();
        // Its place among equal deadlines is the end of its callback, as in
        // node: a timeout the callback set for the same delay is due first.
        int bucket = timer.repeating ? findId(timer.id) : -1;
        if (bucket >= 0 && byId[bucket] == timer) {
            timer.seq = sequence++;
            siftDown(timer.heapIndex, timer);
        }
    }

    /** Milliseconds until the earliest timer, or -1 when there is none. */
    private double untilDue() {
        if (size == 0) { return -1.0; }
        double wait = heap[0].due - now(this);
        return wait > 0.0 ? wait : 0.0;
    }

    // --- lanes and checkpoints ---------------------------------------------

    public static void enter(NtsEnv env) { env.depth++; }

    public static void leave(NtsEnv env) {
        if (--env.depth == 0) { checkpoint(env); }
    }

    public static void microtask(NtsEnv env, NtsResumable task) { env.microtasks.addLast(task); }

    public static void tick(NtsEnv env, NtsResumable task) { env.ticks.addLast(task); }

    static void rejectionCandidate(NtsEnv env, NtsPromise promise) {
        if (env.rejectedCount == env.rejected.length) { env.dropHandledRejections(); }
        env.rejected[env.rejectedCount++] = promise;
    }

    /**
     * Let go of the candidates that have a handler by now, keeping the others'
     * order, and leave half the array free, so that a look at n candidates
     * follows n / 2 rejections.
     *
     * <p>A loop that catches a rejected {@code await} each turn is one
     * checkpoint from start to end, so a list only the checkpoint clears held
     * every promise the loop made. {@code runtime/c} does this in a job of its
     * own, since a release there may run program code; here dropping a
     * reference runs nothing.
     */
    private void dropHandledRejections() {
        int kept = 0;
        for (int at = 0; at < rejectedCount; at++) {
            NtsPromise promise = rejected[at];
            if (NtsPromise.unhandled(promise)) { rejected[kept++] = promise; }
        }
        java.util.Arrays.fill(rejected, kept, rejectedCount, null);
        rejectedCount = kept;
        if (kept > rejected.length / 2) {
            rejected = java.util.Arrays.copyOf(rejected, NtsArrays.growCapacity(rejected.length, kept + 1));
        }
    }

    /**
     * Drain the ticks and microtasks, then report every rejection still
     * unhandled -- node's `processTicksAndRejections`, and `runtime/c`'s
     * function of that name, which this mirrors.
     *
     * <p>After the drain, because a handler attached during the turn handles
     * the rejection and one attached later does not. Only the outermost
     * checkpoint reports: a nested one has not finished the turn. The report
     * is {@link NtsRuntime#uncaught}, whose value-owned message projection is
     * shared with synchronous uncaught throws. The status is 1.
     */
    private static void checkpoint(NtsEnv env) {
        boolean previous = env.checkpointing;
        runJobs(env);
        if (previous) { return; }
        reportRejections(env);
    }

    /**
     * Drain the ticks, then the microtasks, until both are empty, without
     * reporting a rejection: the first half of a checkpoint, and all of the
     * one at module start ({@link #evaluateModule}).
     */
    private static void runJobs(NtsEnv env) {
        boolean previous = env.checkpointing;
        env.checkpointing = true;
        try {
            do {
                NtsResumable task;
                while ((task = env.ticks.pollFirst()) != null) { task.¢nts$resume(); }
                while ((task = env.microtasks.pollFirst()) != null) { task.¢nts$resume(); }
            } while (!env.ticks.isEmpty());
        } finally {
            env.checkpointing = previous;
        }
    }

    /** Report every rejection still unhandled: the second half of an outermost checkpoint. */
    private static void reportRejections(NtsEnv env) {
        for (int at = 0; at < env.rejectedCount; at++) {
            NtsPromise promise = env.rejected[at];
            // Ends the process.
            if (NtsPromise.unhandled(promise)) { NtsRuntime.uncaught(NtsPromise.reason(promise), null); }
            env.rejected[at] = null;
        }
        env.rejectedCount = 0;
    }

    /** One unit of progress: a queued task, a due timer, or a completion. */
    public static boolean step(NtsEnv env) {
        NtsResumable next = env.ticks.pollFirst();
        if (next == null) { next = env.microtasks.pollFirst(); }
        if (next != null) { next.¢nts$resume(); return true; }
        // Waiting for a case to settle is about to cross into a host turn.
        checkpoint(env);
        // `deliver` and not `NtsInbox.drain`, which is what this used to call
        // and which skipped **both** of the things delivery does besides
        // running the work: the liveness count is decremented there, and the
        // microtask checkpoint runs there.
        //
        // So a lane driven by `step` -- which is how `Check` drives the
        // differential -- ran its completions, never returned their credits,
        // and could not reach zero liveness afterwards; `close` then refused
        // with a leak that was the accounting rather than the program. And a
        // callback that resolved a promise had its continuation deferred to
        // whenever something else happened to checkpoint, which is an ordering
        // difference from node in the one place `docs/language/async.md` says there
        // must not be one.
        //
        // It was invisible because no example in the corpus does external I/O:
        // with an empty inbox both spellings do nothing, identically.
        if (deliver(env) > 0) { return true; }
        return env.fireEarliest();
    }

    /** Finish a case run at the differential driver's setImmediate boundary. */
    static void finishTurn(NtsEnv env) {
        checkpoint(env);
        // A case can settle inside a timer callback. Finish that phase
        // without admitting work from the next host turn.
        while (env.size != 0 && env.inTimerPhase(env.heap[0])) {
            env.fireTimer(env.heap[0]);
            checkpoint(env);
        }
    }

    /**
     * Run to quiescence.
     *
     * <p>In virtual time quiescence is "no task and no timer", reached by
     * jumping. In monotonic time it is that **and no outstanding external
     * work**: a lane with a socket read in flight is not idle, it is waiting,
     * and exiting would be the liveness bug the contract is written against.
     */
    public static void drain(NtsEnv env) {
        env.depth = 1;
        leave(env);
        while (pump(env)) { }
    }

    /**
     * Start a program's module: its initializer, then the turn's checkpoint.
     * Returns false when the program has no module evaluation (a module that
     * only declares things, or one whose evaluation lowering dropped whole).
     *
     * <p><b>Every entry starts a module here</b>: {@link NtsMain}, which then
     * runs the loop to quiescence, and the differential's {@link Check}, which
     * then calls the cases. They used to start it each on their own, and
     * {@code Check} ran the initializer without the checkpoint, so whatever
     * module evaluation queued (a module-scope {@code .then}) never ran
     * there, and its output was missing from every JVM comparison (#1595).
     *
     * <p>The jobs and not {@link #drain}: module evaluation is itself a job,
     * so the ticks and microtasks it queued run after it, and timers do not.
     * That is what node's {@code await import()} does before its driver calls
     * the first case.
     *
     * <p><b>No rejection is reported here.</b> Node's driver resumes after
     * {@code await import()} inside the same macrotask and calls its
     * synchronous cases there, so a case can still attach the handler a
     * module-scope rejection lacks: node reports only when that turn's
     * microtask queue empties. {@code NtsMain} reports at the first
     * checkpoint of its {@link #drain}; the differential, at the end of its
     * run's turn.
     *
     * <p>Throws what the program raised, unwrapped from the reflective call,
     * so each entry reports a refusal or a defect in its own way.
     */
    public static boolean evaluateModule(Class<?> program) throws Throwable {
        java.lang.reflect.Method init;
        try {
            init = program.getMethod("¢nts$moduleInit");
        } catch (NoSuchMethodException nothing) {
            return false;
        }
        try {
            init.invoke(null);
        } catch (java.lang.reflect.InvocationTargetException raised) {
            throw raised.getCause();
        }
        runJobs(current());
        return true;
    }

    /**
     * Join a promise on the current lane. Returns whether it settled, leaving
     * the caller to read the value or reason. A quiescent lane can leave a
     * promise pending. As in the native join, each turn finishes its
     * checkpoint, and settlement leaves subsequent host turns queued.
     */
    public static boolean join(NtsPromise promise) {
        NtsEnv env = current();
        if (env.depth != 0 || env.checkpointing || env.joining) {
            throw new IllegalStateException("Cannot join a promise from inside a task or checkpoint");
        }
        // Joining observes the rejection. Record that before running the
        // checkpoint, which otherwise reports an unhandled rejection itself.
        NtsPromise.markHandled(promise);
        env.joining = true;
        try {
            checkpoint(env);
            while (!NtsPromise.isSettled(promise)) {
                if (!pump(env)) { return false; }
            }
            return true;
        } finally {
            env.joining = false;
        }
    }

    private static boolean pump(NtsEnv env) {
        if (deliver(env) > 0) { return true; }
        if (env.fireEarliest()) {
            env.depth = 1;
            leave(env);
            return true;
        }
        if (!env.monotonic || (env.outstanding == 0 && !env.hasTimerWork())) { return false; }
        // A real-time lane can still have a timer that is not due yet, or a
        // completion that has not been published. Wait for the next turn.
        env.waitUntilDue();
        return true;
    }

    /**
     * Park until the earliest timer is due or a completion arrives.
     *
     * <p>`parkNanos` rather than a lock: the wake comes from
     * {@link NtsInbox#post}, which must not block or allocate, and `unpark` is
     * the only primitive that satisfies both. A spurious wake costs one turn of
     * the loop above, which is why the loop re-checks rather than trusting it.
     */
    private void waitUntilDue() {
        double wait = untilDue();
        if (wait < 0.0) {
            LockSupport.park(this);
        } else {
            LockSupport.parkNanos(this, (long) Math.min(wait * 1_000_000.0, 1e15));
        }
    }

    /**
     * Stop accepting work, drop what cannot be delivered, and return every
     * obligation.
     *
     * <p>A zero liveness count is not by itself proof that callbacks and
     * storage were retired, which is why this drops explicitly rather than
     * waiting for the count to fall on its own -- and why the reachability
     * test, not this counter, is what proves a closed environment stopped
     * holding its callbacks.
     */
    public static void close(NtsEnv env) {
        NtsInbox.requireConsumer(env.inbox);
        if (env.closed) { return; }
        env.closed = true;
        // Reclaim rather than drain: work still running on an I/O thread holds
        // a credit, and a single drain walks past it. `reclaim` alternates
        // until every credit is back, waiting for settlement notifications.
        // A scheduler or GC pause cannot turn live work into a leaked credit.
        NtsInbox.reclaim(env.inbox);
        env.outstanding = 0;
        env.microtasks.clear();
        env.ticks.clear();
        for (int i = 0; i < env.size; i++) { env.heap[i] = null; }
        Arrays.fill(env.byId, null);
        env.heap = EMPTY_TIMERS;
        env.byId = EMPTY_TIMERS;
        env.size = 0;
        env.idThreshold = 0;
        // Closing releases what the environment holds, which on the C lane is a
        // release and here is dropping the reference. It matters for the same
        // reason: `EnvTest` asks whether a closed environment has let go of
        // everything it held, and a platform runtime left in this slot would be
        // retained by any lane that still had the environment.
        env.platform = null;
    }

    // ----- the platform slot ------------------------------------------------

    /**
     * Installs the Web-platform runtime for the current environment.
     *
     * <p>Installing over an existing one replaces it. On the C lane that
     * retains the new and releases the old; under a platform collector there is
     * nothing to do beyond the assignment, which is what `Provider::NoGc` means
     * rather than something this lane skipped.
     */
    public static void installPlatform(Object runtime) {
        current().platform = runtime;
    }

    /**
     * The installed runtime, refusing rather than answering null.
     *
     * <p>The pair with {@link #hasPlatform} is deliberate and is the C header's
     * reasoning: a nullable accessor would put the absence into the declared
     * TypeScript return, and bootstrap would then depend on how absence is
     * represented. Ask, then read.
     */
    public static Object platform() {
        Object held = current().platform;
        if (held == null) {
            throw new NtsRefusal("no Web-platform runtime is installed in this environment");
        }
        return held;
    }

    /** Whether there is one to read, without reading it. */
    public static boolean hasPlatform() {
        return current().platform != null;
    }
}
