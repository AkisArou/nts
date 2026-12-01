# Second live memory admission trial (#1200)

The trial ran from November 30, 2026 at 00:08 UTC through December 1 at 00:08 UTC, exclusive. The kernel journal recorded zero machine-wide OOMs. The trial observed heavy agent proofs alongside landing and culprit-search work. One paired agent start waited 96.852 s. It found no measured overlap of two independent heavy agent proofs, the workload that preceded the OOM in [the first trial](memory-trial-1144.md).

## Admission and protection

At 00:05:46.814 UTC the full check published `56a232013ff83074b6cc78fe7f8627026241bf15` as `verified`. The follow-main controller started on `287acb632ae42dcf0491151728a7d2217a019a23` at 00:07:31.674 UTC. Both include #1181's standalone measurements and durable culprit actions (`ddd237ef78`, `ec6fd9c34c`), #1197's whole-landing p90 (`0d9b7ffeae`), and the admitted-growth guard (`e8eddc4621`). The controller's revision and the revision a measurement runs can differ, particularly in culprit probes. The retained revision table resolves each known revision separately.

The shared live line ordered starts by rank and arrival. It required at least 4 GiB after landing headroom and the applicable remaining growth deductions, with host memory PSI `full avg10` below 5%. Landing headroom comes from the current landing charge and recent whole-landing peaks. The guard counts admitted growth in the shared line at the request's rank or higher. The full check admitted the outer measurement on that line and ran its candidate with a private enforcing ledger.

| Rank | Slice under `nts.slice` | CPUWeight | OOM score adjustment |
|---|---|---:|---:|
| Landing | `nts-rlandings.slice` | 1000 | +100 |
| Culprit search and stale verified | `nts-rculprits.slice` | 300 | +200 |
| Agent | `nts-ragentjob.slice` | 100 | +300 |
| Background full check | `nts-rbackgrnd.slice` | 10 | +500 |

All four rank slices read `MemoryHigh=max` and `MemoryMax=max` in all 7,736 in-window samples. The three user-slice ancestors had 12 GiB `MemoryLow` on the first captured reading, limiting effective landing protection at that point. The starting swap inventory lists 15.5 GiB zram and a 16 GiB swapfile. Individual workers and cases retained their own bounds.

### Windows

The receipt window is fixed. The 10 s sampler started at 02:38:40.703 UTC and the private-ledger sampler at 02:40:16.847 UTC. Both kept collecting past the trial cutoff. The first 2 h 31 min have journal and receipt coverage, with sampled PSI and sampled private ledgers missing. The post-cutoff samples help establish the identity and fate of continuing work. The day and phase totals exclude them.

| Phase | UTC interval | What the receipts establish |
|---|---|---|
| Before move | 00:08–09:40 | The shared live line recorded the guard fields. The initial core, wide and records activity includes work that started before 00:08. |
| Disk floor | 09:40–10:12:29.354 | Culprit-rank core `b373cac8cf28` was waiting on the disk floor. Treat the full-check workload from here through the restart as unrepresentative. |
| Planned stop | 10:12:29.354–10:42:43.567 | The coordinator stopped the controller for #1139 and deliberately stopped the independent measurement unit at 10:12:35. Landing continued. The kept move logs record the failed first copy verification and the resumed copy. |
| Restart and retirement | 10:42:43.567–10:44 | Controller `542a29bc084f` launched a new culprit-rank measurement at 10:42:54.876. The coordinator retired the verified backup around 10:43–10:44, increasing free space from about 40.7 to 70.7 GiB. |
| After move | 10:44–10:59:19.083 | The restarted core ran with the private ledger. |
| Private-ledger stall | 10:59:19.083–12:16:26.886 | The restarted core queued its unfittable 4 GiB growth. The measurement returned a held outcome after reaching its stall bound. |
| After stall | 12:16:26.886–21:34:08.898 | The next core, `1669fb300d52`, also reached the stall bound. Later core and culprit probes returned red or green verdicts. |
| #1252 landed | 21:34:08.898–23:05:53.693 | The successful landing was `455c51cc69`. Subsequent controllers contained it while the active culprit probes still measured older candidates. |
| First measured probe with #1252 | 23:05:53.693–23:20:40.016 | The `4699d963fef4` probe ran with #1252 and persisted its result at 23:20:16.385. |
| First core with #1252 | 23:20:40.016–Dec 1 00:08 | The controller started the core at that same revision. It was still active at the cutoff. Its terminal receipt arrived at 00:21:55.420 and the replacement controller reported it red at 00:22:19.289. |

## Waits, wall time and pressure

The [decision table](memory-trial-1200.tsv) gives live starts and completed waits by rank and requested size. For live wait rows, the size bands are requested GiB. The observed fields give count, total seconds and maximum seconds for waits of at least one second. The shadow field counts same-ID flags, and coverage counts starts. There were 12,573 starts and 9,410 such waits, totaling 52,374.8 s (14.55 job-hours). The count includes short per-project admissions from the #1179 scan and some real-run fixture requests, so it is a request count and depends on the workload. The longest completed wait was 1,891.1 s for an agent-rank oracle dependency capture at 23:55:19.631. The 247 landing-rank requests had one wait of at least one second, 2.088 s. The 40 culprit-rank requests had one, 1.167 s. At cutoff 543 live starts had no matching end. Five closed after cutoff, including #1253's `0e9937f4` at 00:21:17.504. The other 538 have no end receipt in the retained capture. Some inherited leases and short jobs do not write matching endpoints, and cancelled waiters without a start receipt remain outside these totals.

The shadow ledger flagged 1,870 same-ID starts and 270 other IDs. This records queue exposure at the observed state. The shadow has no wait duration or alternate execution, PSI, timeout, or OOM verdict. The captured shared legacy history has no file for the trial dates. Zero captured shared enforcing rows leave historical enforcement waits unknown. The private ledgers and the #1252 growth ticket are separate observed evidence.

Of 48 landing results, 39 landed and nine were refused. There are 44 execution wall times, with median 612.5 s and maximum 1,090 s. The successful median was 613 s. The per-landing register also records first-checking-to-result time. The phase wall medians in the decision table include the mix of checks and early exits in each phase.

All 12,573 recorded p90 values reproduced from eligible peak receipts. The observed range was 12.15–13.35 GiB. At least 16 recent whole-landing peaks were already eligible, so the legacy warm-up fallback never supplied the p90. The trial captured 44 whole-landing peak publications and 50 other landing-rank peaks. The long refused #1252 candidate `f89bedfc74c1` had a whole-landing peak and remained eligible. The early refusal of `c170ea2fc34b` had no execution wall time and supplied no whole-landing peak. The receipt's whole-landing classification determines eligibility.

900 starts had a same-ID roughly one-minute settle inside the window. MemAvailable was below 4 GiB at 23 settles and host full avg10 was at least 5% at five. The largest paired MemAvailable drop was 13.02 GiB. These are measurements of host conditions around the starts. Across all starts, 10,352 recorded a nonzero open-growth deduction.

| Scope | Covered seconds | PSI some / full seconds | Peak full avg10 | `memory.events high` increase |
|---|---:|---:|---:|---:|
| Host | 77,350.0 | 443.375 / 293.563 | 8.67% | — |
| Landing | 77,350.0 | 170.965 / 69.530 | 5.95% | 1,380 |
| Culprit-search | 77,350.0 | 90.757 / 78.932 | 7.50% | 520 |
| Agent | 77,350.0 | 99.196 / 77.792 | 4.72% | 304 |
| Background full check | 77,350.0 | 100.540 / 93.136 | 24.82% | 0 |

The longest gap between consecutive host and rank samples was 10.033 s. Deltas use consecutive samples with the same boot and cgroup identity and discard intervals with a counter reset or a gap over 25 s. Hierarchical `high` includes bounded children. The rank slices recorded zero change in `cpu.stat throttled_usec` over the sampled span. Time attributable to descendant memory caps and unsampled CPU quota time are missing.

The first-three-minute table has two-sample agent and landing rank deltas for 33 of 49 landing runs or results, including the held run `dbb82f5a582b`. Coverage ranges from 20 to 170 s per row (median 170.0 s). None of those intervals added agent-slice high events. The worst observed agent full stall in these windows was 2.412 s over 170.003 s during #1216. Full landing execution has 42 paired rank pressure receipts and 33 sampled work-cgroup spans. #1216 had the greatest sampled landing work-cgroup full stall, 4.629 s over 679.991 s (69 points, longest gap 10.011 s), equal within rounding to its end receipt. The landing rank accumulated 4.918 full-stall seconds during the same gate execution. The rank's highest avg10, 5.95%, was during the #1252 refusal `eb108df029ff`. Seven landings lack the rank receipt pair and 16 lack a sampled work-cgroup delta.

Among agent-ranked requests with end PSI counters, 926 had a sampled cgroup span (924 distinct cgroups). The largest sampled agent work span by full-stall time was `4694f796` at 04:35, with 5.660 full-stall seconds over 620.000 s (63 points, longest gap 10.011 s). Its end receipt independently reports 5.660 s. For the other agent request rows without a sampled delta, the per-request table retains their end counters and the missing coverage. The background bench session recorded 31.643 sampled full-stall seconds over 13,040.000 s. Observed landing stalls were much smaller than #1144's OOM incident. The trial did not measure what an on-demand cap would change.

### Heavy overlaps and growth

A heavy job asked for at least 8 GiB or reached the bin on an attributable peak or growth request. The per-job evidence retains the whole-landing, anon + kernel + shmem, and cgroup peak bases separately, with observation times and a cutoff flag. Cgroup peaks can include cache. A qualifying cgroup reading still counts when the same job has a lower anon + kernel + shmem peak. Sampled peaks from reused service paths require a populated boot-and-inode instance within the request interval. An instance shared by multiple requests cannot supply each with its lifetime peak. Lifetime peaks cannot be added as simultaneous charge. Jobs are paired by overlapping receipt or summary intervals and independent run and cgroup identities. Landing pairs use the gate work interval when its pressure endpoints are available. Where the gate inherited its start lease, the landing selection request supplies the observed wait. Agent gates with a known work interval and no own start receipt carry a missing wait.

There were 74 heavy jobs with interval evidence and 46 pairs. Of these, 17 were culprit/landing, eight background/landing, four background/culprit, 10 agent/culprit, four agent/landing, two agent/background and one background/background. Eight pairs lacked a two-sample host pressure span and paired work-cgroup spans, mainly early in the day. The remaining 38 have independently verified host and both work-cgroup PSI deltas. The largest host full stall in a sampled pair was 15.697 s over 3,240 s, alongside #1243's `e914b1d6` and core `1669fb300d52`, which returned held. Their work cgroups recorded 2.342 and 5.893 full-stall seconds, respectively. In `7a21d7a0+d2ff3821`, the landing and agent work cgroups had 0.641 and 1.328 full-stall seconds over 290 s each. Their respective rank totals were 0.814 and 1.360 s.

Seven of 12 paired heavy agent jobs had a matched start wait. The median was 0.126 s and the range was 0.072–96.852 s. The three jobs with no heavy partner yielded one wait, 0.105 s, a limited same-day reference. Paired and unpaired heavy landings had median waits of 0.145 and 0.149 s. The 12 paired heavy culprit starts had a 0.058 s median and no unpaired reference. Seven paired background starts had a 0.197 s median and a 758.394 s maximum.

Four hourly full-check counts qualify on sampled cgroup peaks, at 04:00, 05:00, 13:00 and 20:12. The last, `1f61c76b`, waited 758.394 s. At 20:16:50.703 its populated cgroup inode `294034217` recorded an 8.664 GiB peak and 8.517 GiB current charge during its overlap with culprit core `b0520e0a`. Over the 250 s covered in that pair, their cgroups accumulated 0.343 and 0.462 full-stall seconds. The 13:00 count recorded 12.947 full-stall seconds over 320 s while both an agent proof and a culprit core were active. The count was a background job.

#1243's `24e2f8c0` reached 10.119 GiB on its sampled cgroup peak and 7.515 GiB on the anon + kernel + shmem basis. It waited 96.852 s and overlapped core `340a7a66`, the private-ledger stall run. The agent's work cgroup recorded 1.927 full-stall seconds over 2,600 s within the overlap. #1253's `0e9937f4` waited 0.321 s and reached 8.738 GiB before cutoff on its cgroup peak. Its later anon + kernel + shmem publication was 7.956 GiB. It overlapped core `c4e2d4d0` through the cutoff and accumulated 2.201 work-cgroup full-stall seconds over the sampled 650 s.

The held landing `dbb82f5a582b` ran from 09:18:35.290 to 09:55:25.720 while culprit core `3101df77` was active. Its 20 GiB growth `c44ff553` and 9.358 GiB gate cgroup peak both qualify it for the overlap register. The landing work cgroup accumulated 0.952 full-stall seconds over 2,200 s within the pair. The gate summary and pressure receipts supply the interval. Its peak was ineligible for landing p90.

The register retains 86 growth links from 79 distinct requests. For example, #1243's `038aa8c3` overlapped consecutive culprit cores and started with 3.99 GiB of shared growth deducted. Its linked 1 GiB growth `3de2b037` waited 0.055 s. The receipt records 18.87 GiB available, 4.73 GiB deducted for open growth, no landing headroom, and 14.14 GiB remaining. A minute later it recorded 11.79 GiB available and host full avg10 of 0.20%. The first core returned held and the second red. #1144's two agent proofs peaked at 15.54 and 13.00 GiB and overlapped each other during higher-ranked work. This day's paired agent jobs reached 8.12–10.30 GiB on their listed bases, singly.

**Separate full-check ledgers leave growth uncounted.** There were 8,527 shared starts bracketed by matching owner and private request IDs with positive remaining growth at both readings, across 31 private requests. None of those IDs appeared in the corresponding shared deduction. For 2,015 starts, subtracting even the smaller adjacent private reading from the recorded room would put it below 4 GiB. The comparison uses adjacent snapshots and leaves the scheduler's alternate ordering and simultaneous residency unknown. The omission is the #1201 gap.

## Kernel OOM and timeouts

The kernel journal recorded 1,108 `CONSTRAINT_MEMCG` event lines and 1,471 deduplicated cgroup victim records. There were zero `CONSTRAINT_NONE` events, zero global victim records, and zero events with other constraints. Counts are separate because group kills and repeats can produce several victim lines per event. The constraint paths place 724 events under landing, 158 under culprit-search, 155 under agent and 10 outside the NTS rank slices. Another 61 paths were missing or truncated. The rank counts include intentionally bounded fixture descendants. A hierarchical run's OOM counter alone cannot establish that its outer unit was killed.

The production lifecycle register reconciles 48 standalone measurement unit launches with durable outcomes, plus one bench-build with its own green summary and end receipt. Forty-seven standalone outcomes arrived by the cutoff and one afterward. Twenty-four further `full check run` rows came from test scratch and remain visible in the register. One culprit probe, `92f5b1b4` for `e00c276d3218`, launched around 09:10:47 and has no shared admission or run summary. Its durable outcome at 09:10:58.641 was held because the run wrote no summary. The controller acknowledged it at 09:11:02.813. There is no observed loss of a higher-ranked outcome.

The planned stop of `b373cac8cf28` produced a held measurement outcome at 10:12:35.133, which the restarted controller consumed. The `542a29bc084f` unit carried measurement request `4cc27bb8` through controller changes and returned a held outcome. Its eight hierarchical OOM kills include cgroup-constrained descendants. The terminal hold is explained by the private ledger and stall bound. The fixed-revision core `4699d963fef4`, request `8dc14d5c`, likewise retained its outcome through controller changes. The unit journal and standalone outcome bind the same request after the cutoff.

### The private-ledger stall and #1252

In the `542a29bc084f` run, request `5b334e8b` held 20 GiB and growth `7494c872` asked for another 4 GiB. The retained ticket sets `fits=false` and names its parent, process birth and cgroup inode. The pre-fix scheduler left the growth queued, while the gate logs repeatedly reported that the request could not fit even if every admitted job ended. The scheduler and terminal receipts show a 4,412 s stall bound and a held result. The subsequent `1669fb300d52` run also held at its stall bound.

#1252 changed how the private enforcing runner plans growth against its capacity. The first measured probe and first core carrying it both returned ordinary red verdicts, including the latter's post-cutoff outcome. Neither had the earlier core stall-hold signature. They are two observations at one candidate revision. They establish that this revised path finished those measurements, with #1201's shared visibility gap still open.

One landing step reached a gate bound. The `dbb82f5a582b` doctests step exceeded its 1,748 s landing wall ceiling. Held full-check measurements, fixture timeouts and deliberate SIGTERM controls have separate receipts. The captured tooling logs include census wait and runaway-phase failures during the #1252 attempts. Those fixture durations and synthetic user-bus messages do not establish another host timeout.

## Sampler CPU

The cutoff collection's isolated sampler benchmark lacked Node on its service path. A separate check after cutoff used Node 26.13.0 by absolute path on the rebased tree and the production callbacks. Across three batches per arm at the nominal 240 calls per minute, the median landing sampler cost was 13.63 CPU ms/min and the non-landing sampler cost was 3.76 CPU ms/min. The all-ranks snapshot cost 0.54 CPU ms/start. These are isolated callback costs. The historical CPU cost of all sampler threads during the day is missing.

## Deletion card

**Keep reservation enforcement available for #1147.** The deciding gap is the absence of a representative overlap of two independent agent proofs at #1144's demand while higher-ranked work is active. The observed pairs include a 96.852 s agent wait, short measured work-cgroup stalls, zero global OOMs and no observed lost higher-ranked outcome. The initial sampling gap and single unpaired agent wait limit the comparison. Test the missing overlap with both growth streams visible to the shared line, worker and landing PSI spanning the overlap, and durable terminal receipts for the higher-ranked runs.

## Retained evidence

Raw inputs, source and reduction scripts, and detailed rows are in `~/.cache/nts-scratch/1200/trial-report/`. The immutable capture includes pre-window context, the sampler's later cutoff, and separately identified post-cutoff lifecycle evidence. `fixed/` uses the requested trial window. `fixed/overlap-evidence.tsv` has the row per independent heavy pair. `fixed/raw-pressure-crosschecks.tsv` preserves the raw endpoint counters and identities for 38 sampled overlaps (host and both work cgroups) and two worst whole-job cgroup spans. Counter resets, gaps and missing matches remain visible. `fixed/heavy-peak-evidence.tsv` preserves the peak bases and sampled cgroup identities. `fixed/live-post-cutoff-ends.tsv` keeps the five late closes, and `fixed/full-check-lifecycle.tsv` includes the unmatched held probe.

Run `sha256sum -c SHA256SUMS` from that directory to verify the retained artifacts. `sh reproduce.sh` regenerates the fixed-window reductions and `fixed/decision.tsv`, which is byte-identical to the committed decision table. The `SHA256SUMS` manifest digest is `d7da14a9e4eb9b462544707f7ad934004542b066f8401d0f6d83cd1d93db1ba3`.
