# Rank slices and live memory admission trial (#1144)

The trial ran from 2026-11-28 13:20 UTC through 2026-11-29 13:20 UTC, exclusive. One machine-wide OOM killed the full-check controller and interrupted a culprit-rank core run. The two concurrent agent proofs had three admission or growth requests that the shadow ledger would have held. Keep the ledger's reservations available pending another uncapped trial with a guard against overlapping heavy growth. The day shows the cost of the static caps and the latency benefit of live admission for landings. It leaves the safety of removing all reservation enforcement unproven.

## Admission and protection

The live line granted its head by rank and arrival when MemAvailable less the uncharged headroom of a running or queued landing was at least 4 GiB and host memory PSI `full avg10` was below 5%. A request's recorded byte estimate had no effect on that decision. Waiter files lived under `~/.cache/nts-gate/admission-trial/waiters/` and identified live owners by process birth. Old trees used `~/.cache/nts-gate/admission/` with an enforcing ledger. The full-check controller admitted standalone probes before starting their units, then gave the candidate its own ledger. Work inside a pre-change probe could still use the private ledger.

| Rank | Slice under `nts.slice` | CPUWeight | OOM score adjustment |
|---|---|---:|---:|
| Landing | `nts-rlandings.slice` | 1000 | +100 |
| Culprit search and stale verified | `nts-rculprits.slice` | 300 | +200 |
| Agent | `nts-ragentjob.slice` | 100 | +300 |
| Background full check | `nts-rbackgrnd.slice` | 10 | +500 |

CPU weights became shares between rank slices. Several concurrent jobs in one rank shared that slice's weight. Existing step and case `MemoryMax` settings still bounded individual workloads. The owner had configured 12 GiB MemoryLow at each ancestor (`user.slice`, `user-1000.slice`, and `user@1000.service`) from the start. The retained in-window read confirms all three at 12,884,901,888 bytes. They cap the effective protection even when the two lower cgroups request more. The machine had 15.5 GiB of zram at priority 100 and a 16 GiB swapfile at priority 10.

### Windows

All times are UTC. The phase labels match the [decision table](memory-trial-1144.tsv).

| Phase | Interval | What the records show |
|---|---|---|
| `zero-cache` | Nov 28 13:20:00–13:22:54.353 | The candidate was already running. Its 13:08:59.509 warm-up snapshot had p90 and both MemoryLow values at zero. All three lower-rank caps were 29,029,826,560 bytes (27.04 GiB). The first cache-inclusive run peak was 17,453,801,472 bytes at 13:22:54.353. The public result for `901f0dd8b310` followed at 13:23:06.594. |
| `static-distorted` | 13:22:54.353–17:10:20 | The 13:25:16.103 start confirms p90 17,453,801,472 bytes, both MemoryLow values rounded up to 17,454,596,096, and all lower MemoryHigh values down to 11,576,279,040. The first observed cap at 13:25:16 was sampled with no populated landing slice. At 15:01:04.524 a larger p90 drove MemoryHigh down to 10,999,562,240 bytes (10.24 GiB). At 17:09, a stale-verified core run held about 10.4 GiB inside the agent slice under a pre-trial controller. The coordinator saw its `high` counter at about 12.3M, agent `full avg10` at about 65%, and host `full avg10` at about 49% (`avg300` about 70%). That regime distorted the trial's early comparison. The worker placement incident has a separate guard in #1157. |
| `manual-brief` | 17:10:20–17:11:02.030 | A manual change lifted all three lower-rank caps. A landing oracle capture got through at 17:10:48.533 with `full avg10` 4.53%, after 663.1 s in its live line. The 597 s in the coordinator's outage note was an in-progress wait. The 17:11:02.030 growth snapshot shows the finite caps back. |
| `static-restored` | 17:11:02.030–18:08:59 | The static writer could reapply caps. The report keeps this period within the rollout distortion and separate from the first outage. |
| `manual-monitor` | 18:08:59–20:37:32.017 | The coordinator repeatedly set the three lower caps to infinity with a monitor checking within roughly 20 s. Starts sampled both infinity and finite values. The 18:36:52.985 worker snapshot is the first observed zero on the new basis and shows zero MemoryLow with the caps lifted. The 19:22:26 snapshots of candidate `9823294ac9ee` also show zero. Its basis-tagged peak ended that candidate warm-up at 19:28:25.562. |
| `uncap-transition` | 20:37:32.017–20:57:00 | `5a95f0947118` landed to give all lower slices `MemoryHigh=infinity`. At 20:39:10.866, pool 25's #1145 `nextest eval cargo-one` on `b5fc81945e` still sampled a finite 11,048,845,312-byte cap. The unit launched at 20:39:10.717. The pool rebased at 20:41:34 and its `cargo-full` admission at 20:41:49.808 saw infinity. The manual monitor stopped after the 20:47–20:57 interval with zero reapplications. |
| `uncap-cache` | 20:57:00–21:00:03.855 | The cap monitor had stood down. The candidate for the new basis finished sampling at 20:59:56.373, before the public landing. |
| `post-merge-first-peak` | 21:00:03.855–21:25:47.181 | **The expected second zero-p90 window did not occur after merge.** The basis reader included an earlier 16,126,390,272-byte peak from refused candidate `9823294ac9ee` and the successful `422847bbbc50` candidate's 15,636,168,704-byte peak. All 27 start snapshots after merge show nonzero p90. The new reader saw 16,126,390,272 and the cache-basis reader still saw 17,980,997,632. The first post-merge basis peak was 14,474,280,960 bytes at 21:25:47.181 (`e62ca932c74c`). The earlier refused run entered a p90 intended to cover full landings (#1197). It was the largest eligible peak in this small set. |
| `uncapped` | Nov 28 21:25:47.181–Nov 29 07:22:00 | Basis-tagged records measure anon + kernel + shmem. The old 17,453,801,472-byte row includes cache and the new reader excludes it by basis tag, without any correction to the source value. Old trees still supplied cache-basis values during the mixed rollout. |
| `global-oom` | 07:22:00–07:33:00 | The incident window includes the lead-in, kernel kill at 07:26:27.131, and the end of the affected landing. |
| `uncapped-after-oom` | 07:33:00–13:20:00 | Post-incident observation through the cutoff. |

The initial static-cap segment before 15:01:04.524 lies within the broader 13:22:54–17:10:20 exclusion. It had 57 live starts, five waits totalling 278.7 s, and 18 matching shadow holds. Its four timed landing results include the warm-up candidate. The uncapped-policy signal begins at the 20:37 merge and the monitor overlap ends at 20:57. This rollout gave no on-demand MemoryHigh arm to measure.

## Waits, wall time and pressure

The decision TSV gives starts and actual waits in seconds by asked size (<1, 1–<4, 4–<8, ≥8 GiB, or unknown). A wait is at least one second. The three observed wait fields are count, sum and maximum over completed starts. The shadow fields give the number of distinct would-wait decisions and the maximum duration, which is **missing**. The shadow ledger logged refusals at the live workload's current state and then admitted the requests. It did not retain those denials until the requests could have started under enforcement. Joining the same ID shows which live starts would have queued, including growth requests. It cannot replay the future execution order, wait duration, landing wall time, PSI, timeouts, throttling or OOMs. Each corresponding ledger cell remains missing. The earlier sprint census used a different workload with enforcement and reported about 19 job-hours of head-of-line wait per day and a 28% landing wall share. Those are historical context.

There were **1,352 live starts**, of which **125** waited at least a second. Those waits totalled **6.31 job-hours**. The longest completed wait was 1568.1 s for 1148 refresh own pool tree install inputs for review proof at 17:39:01.669 UTC. The shadow ledger would have held **453** of these starts and recorded **2,156** additional would-wait IDs without a matching live start. The enforcing ledger retained 13 completed waits totalling 853.6 s and 151 unresolved snapshots, grouped by request ID. The enforcing receipts include 13 agent-rank IDs. These populations differ, and the phase and size rows preserve the division.

The complete request register identifies the route for each observed ID and gives a Git revision and cohort where a run summary, candidate identity or pool history resolves them. The launch revision is missing for descriptions without provenance. A trial-live start proves the admission owner's code supports the live route. It can still wrap an older candidate. An enforcing receipt proves the old ledger route. The retained enforcing history covers November 28 only. Its unmatched wait records give a lower bound through the last observation, while cancelled live waiters without start receipts are missing. These gaps prevent a starvation or aging conclusion.

Of 72 closed landing results, 62 have execution wall time. Their median was 486 s. The 44 successful timed results had a 548.5 s median. In the distorted period, the timed median was 890 s. The later uncapped phases had medians of 437.5 s before the OOM window and 530 s after. Across the day, 2 of 420 live landing-rank admissions waited at least a second (670.3 s total). Their largest wait was 663.1 s at the first manual override. The shadow ledger flagged 177 of the same landing-rank IDs, without hypothetical wait durations. The cutoff left 322 live starts without a matching end receipt. Unmatched starts also include nested job lifecycles that lack a recorded end, so the count describes coverage. Only terminal landing results inside the window contribute to wall time.

Landing wall is the result's `wall_s` for execution after selection. The per-landing rows also preserve first-checking-to-result time. Latency changed alongside #1136's reached-test selection, differently sized checks, manual cap overrides and first-red cancellation. Execution time across these phases cannot isolate the admission policy. Landing-rank wait totals use separately logged live requests and can include selection, build and oracle capture.

Machine PSI uses cumulative `some` and `full` microseconds from run diagnostics, differenced across the actual covered span in each phase. Where concurrent reads stamp before sampling, the cumulative series uses its running maximum. Avg10 maxima are sampled percentages. The settle rows pair a start with its roughly one-minute receipt using the same ID. They show what was happening on the machine after that start.

The static-distorted snapshots span an agent-slice increase of 2,601,137 high events and 123.24 full-stall seconds. The restored-cap interval adds 2,425,153 high events and 343.02 full-stall seconds over its sample span. The 17:09 coordinator readings are point observations. Separate diagnostics observed 80.37% host full avg10 at 17:09:09.368. Across 723 matched one-minute starts, 54 settled below 4 GiB of MemAvailable and 32 reached at least 5% host full avg10. The largest paired fall in MemAvailable was 17.09 GiB. The global OOM interval recorded 198.32 host full-stall seconds in 659.8 covered seconds and a 96.58% peak full avg10.

`landing-first-3min.tsv` gives the agent slice's `memory.events high` delta and PSI `some` and `full` seconds for each landing's first three minutes, over the actual span covered by start snapshots. It also gives each landing's own peak sampled `full avg10` where a slice pressure record joined. Of 62 landing rows, 60 have a usable two-sample agent delta, with a 9.3 s median observation span, and 42 have a joined landing PSI peak. Every covered agent interval had zero high-event delta. A zero applies to the sampled span. During the broadly uncapped phases, finite caps could survive in children, and the rank's hierarchical `high` includes child events. Memory PSI is time stalled from memory pressure. Exact seconds attributable to a MemoryHigh cap are missing, as is the historical CPU-quota `throttled_usec` series. The table marks both fields missing for every phase.

**Is landing MemoryLow alone enough?** The uncapped observations include severe landing memory stalls, most notably 146.17 full-stall seconds and a 71.97% slice peak during #934 at the global OOM. Before the incident, a different landing peaked at 10.26% and accumulated 10.91 full-stall seconds. MemoryLow alone did not keep the observed landings free of pressure. The trial did not isolate direct reclaim on the landing or measure an on-demand cap, so it cannot establish that an on-demand cap would pay for its worker cost.

## Kernel OOM and timeouts

The kernel journal has **1,566 cgroup-constrained OOM event lines**, with **2,115 deduplicated cgroup victim records**, and **one global OOM and victim**. The cgroup counts include deliberate fixture kills and group kills at bounded descendants. Each process-victim line is deduplicated against repeats for the same PID inside three seconds. The event and victim counts measure different things. The global controller kill belongs to infrastructure, and the measured core's loss belongs to that incident. Neither is a timeout or a workload's own MemoryMax breach.

### How did the two agent proofs reach a global OOM?

At the OOM, the two agent proofs overlapped the core measurement, the full-check bench, #934's landing, and other work. Their starts were staggered. The table shows the live readings at each proof admission. The guard rechecks available memory and PSI on entry, then holds no capacity for later growth. The #1108 build precursor also passed at 05:35:21.346 with 19.43 GiB available, 5.66 GiB after headroom and PSI 0%.

| Agent proof and request | UTC | MemAvailable | Room after landing headroom | Host full avg10 | Recorded ledger |
|---|---:|---:|---:|---:|---|
| #1108 survey start `1e8b5f29` | 05:35:31.521 | 18.95 GiB | 4.45 GiB | 0.00% | No refusal emitted |
| #1108 survey 10 GiB growth `2cd63422` | 05:37:45.665 | 18.36 GiB | 4.81 GiB | 0.17% | No refusal emitted |
| #1108 survey 11 GiB growth `b874fd5d-2668-4dc8-b9c1-5db319dc2eed` | 05:37:46.276 | 17.65 GiB | 4.18 GiB | 0.17% | Would wait, ledger room −3.15 GiB |
| #1167 whole-first start `0a60dc74-4aca-4e6f-9663-47564d01ba09` | 07:14:20.039 | 4.47 GiB | 4.47 GiB | 0.43% | Would wait, ledger room −20.86 GiB |
| #1167 whole-first 9 GiB growth `e4c696dc-0c29-4b16-b405-123b42cfe2a6` | 07:15:02.139 | 4.65 GiB | 4.65 GiB | 0.22% | Would wait, ledger room −24.27 GiB |

The live floor was 4 GiB and the PSI ceiling was 5%. A minute after #1167's growth, MemAvailable was down to 3.26 GiB and PSI was 1.38%. Its run summary eventually reported a 13.00 GiB peak. It passed tests and closed at 07:32. The separate `whole-measured` run started after the kill, at 07:45:49.549. The #1108 survey recorded an anon + kernel + shmem run peak of 15.54 GiB at 08:15. Both are lifetime peaks and cannot be added as simultaneous residency at 07:26. The OOM dump reports 23,760,864 kB of swap still free and the Normal zone below its minimum watermark at the sample instant. The host's pressure maxima rose after the permissive start readings. The coordinator recorded memory PSI full avg300 at 12.9% at about 07:32 and a one-minute load average of 183 at 07:48.

**Verdict:** The fixed live floor admitted two individually eligible proofs and their growth while leaving their future concurrent demand uncovered. The ledger would have held #1108's second growth and both named #1167 requests. Its snapshots cannot establish that full enforcement would have prevented the eventual OOM.

### Why did it kill the controller?

The kernel logged `CONSTRAINT_NONE` and killed PID 1773224 in `nts-rbackgrnd.slice/nts-full-check.service`. The tasks dump gives the controller +500, 117,668 swap entries and 32 resident pages. The #1167 runner PID 1909248 had +300. The allocating process PID 984653 had +200. Linux's calculation uses process RSS, page tables, swap and the normalized adjustment. Applying that calculation to the dump ranks the controller above the agent processes and the other +500 entries. The victim's own adjustment matched the background rank in AGENTS.md. [Linux OOM victim selection](https://github.com/torvalds/linux/blob/master/mm/oom_kill.c).

The controller had started supervising `core-5651c65133ed-20261129T062624Z` about an hour earlier. The measurement waited 1,259.3 s in live admission and started at 06:47:35.545 in the culprit slice, about 39 minutes before the kill. The user manager stopped the controller's unit with result `oom-kill`. The user manager restarted the controller at 07:27:24, and it began a new measurement for `a620d5c3ed` at 07:30:59. The interrupted core lacked an adoption route in that build. #1181 subsequently landed standalone, adoptable measurements as `ddd237ef78`.

**Verdict:** Per-process OOM scoring selected the background controller as intended by its own rank, and the coupling of its lifetime to the measurement lost higher-ranked work.

### Timeouts

The e76df289f841 spinner fixture failed after 121.4 s before the 17:09 outage. Its admission had read host PSI. The owned-observations fix in `3dc798a204` landed with `422847bbbc50`. The 115821786823 landing recorded three distinct `spawnSync` timeouts at 305.5, 311.4 and 306.2 s (inner gate, compiled axis and measured TypeScript width). The coordinator traced these to machine slowness at approximately 208 load. Two later spinner failures, `8965b7087c6b` and `cf755691aa6b`, had the 120 s lifecycle signature, with cause unresolved in these receipts. #934's tool suite recorded user-manager connection timeouts in four named failing fixtures around the global OOM. Its verdict was a tooling failure. The #1108 survey reported a separate final SIGTERM grace timeout at 08:16:27. The decision table's gate-step-bound counts use terminal gate summaries and exclude these fixture and unit events. The shadow ledger recorded no timeout or retry outcomes.

## Sampler CPU

A separate read-only check used Node 26.13.0 and the production sampler methods unchanged from `422847bbbc50`. Three batches per arm measured thread CPU over 12,000 samples per run-sampler arm, with live cgroup reads and warmed code. The median per-call cost scales to the runner's 250 ms cadence (240 calls/min). The landing sampler took **13.03 CPU ms/min** (12.94–14.17), and the non-landing sampler took **3.45 CPU ms/min** (3.34–3.49). The all-ranks start snapshot separately took **0.51 CPU ms per start**. These are isolated callback costs at the nominal cadence. The first check tried per-call CPU measurements and hit timer granularity, so the report uses the batched measurements. The trial logs lack a per-minute CPU counter for concurrent sampler threads and the rest of the memory clock. Those historical totals remain missing.

## Deletion card

**Keep the ledger's reservations available.** Retain recording and a rollback route while testing a safeguard for overlapping heavy starts and growth under the uncapped policy. The three matching ledger refusals preceding one global OOM and a lost core run preclude deleting reservation enforcement on this day's evidence. The recorded live landing waits and the large number of shadow hold decisions also argue against immediately restoring the old global queue. Evidence that would change the recommendation is a representative repeat day with the controller-survival fix and the basis corrected for partial landings, no machine-wide OOM or lost higher-ranked run, and matched heavy overlaps with low waits and bounded worker and landing memory-stall time. Preserve injectable host observations and explicit kernel and timeout accounting in either case.

## Retained evidence

All raw inputs and reductions are under `~/.cache/nts-scratch/1144/trial-report/`. The capture filters timestamped rows at the 13:20 cutoff and keeps the pre-window candidate start, coordinator observations, separate sampler check and Git lineage as explicitly identified context. `SHA256SUMS` binds each artifact to its raw source excerpt or reproduction script.

| Scratch path relative to the directory above | SHA-256 | Evidence |
|---|---|---|
| `ledger.jsonl.gz` | `753af310bec5286255be04771ff4e32e6574e7fbf029a6d70aca4c5a4166d4b2` | live and enforcing ledger records, run peaks and rank snapshots |
| `landing-results.jsonl.gz` | `df837f80fc8e027b5d0154bdd1a722ee8659c612709332f33e1cc65118f4917f` | landing verdicts and wall time |
| `run-pressure.jsonl.gz` | `36aad4b1930e017fdd42e75b9df5841a3c8ec2c40518a67c44ad9f74dd306a64` | timestamped PSI readings projected from diagnostics |
| `run-metadata.jsonl.gz` | `9a4721c7e0119264ff6aea433ffdd0c08df5fd54dbca24f9812f765150d563e8` | run and step receipts |
| `kernel-oom.log` | `80fbe14879935553fe71d869596dd50c7f327b2ae2b940fb4ae76d7c81a1b6ea` | window-bounded kernel kill lines |
| `global-oom-kernel.log` | `7bfd8403def29b05dca290f9ca940286907afa783a5939ba7017ca594772dc69` | complete 07:26 kernel excerpt |
| `controller-journal.log` | `f29cf6a7a14f0e0d82afc1f38c2993414664c2d0de264b6f2ffb56811914b0b6` | supervisor run and OOM receipts |
| `proof-journal.log` | `a0ed32b9220d158b7a7c0c2a8699528f18a45411e3ec8b92d61150a22127f1dc` | agent proof unit receipts |
| `fixture-timeout-extract.log` | `02918bcfdcb8833c9ab3fe73fb4efb9ba2120b226aab922d50ed760432492b38` | candidate timeout evidence |
| `landing-first-3min.tsv` | `bf29943bd8575b65c8211d047a6b9d384eeed94731ea53b2b18684d16cb0d954` | per-landing agent events and PSI |
| `request-lineage.tsv` | `c8c4ca8d4b069dc463b0fc90d18c287c88b228d5c38dc0b33c263ea49345e9ce` | per-request code cohort and available revisions |
| `sampler-cpu.log` | `cdfcc52379eb43f843ae86712f0759bdb8b6c14e7fbf0ba8468d2522f96ac814` | sampler check journal |
| `SHA256SUMS` | `f9e64e12d9953200120b4dad17a2ed8106138687fdb76bb7b32fa33b6dd24481` | remaining raw context, scripts and reductions |
