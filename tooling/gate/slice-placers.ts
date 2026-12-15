// Where tooling places work in a named slice. systemd creates a missing
// slice and each missing ancestor implicitly, bound to nothing and never
// stopped: thousands of such empty memory cgroups starved the kernel's
// reclaim into global OOM kills (#1369). Each placer below either places in
// a rank slice, joins a slice it started bound to its owner, or checks the
// placement through bound-slice.ts's requirePlacement. Review each new
// caller for the cwd, environment and descriptors carried by the launch:
// a run's private scratch stays in its hierarchy or in a unit bound to it.

const PLACERS: Record<string, string> = {
  "tooling/gate/scopes/bound-slice.ts": "requirePlacement before each start; rankedScopeArgs places through toolingSliceArgs",
  "tooling/gate/tooling-slice.ts": "toolingSliceArgs: the enclosing run's bound slice or a rank slice",
  "tooling/gate/test-unit.ts": "requirePlacement('join') for a test unit's --slice",
  "tooling/census/worker-memory.ts": "requirePlacement for its aggregate; workers' scopes in their own bound worker slices",
  "tooling/gate/admit.ts": "a job's scope in the slice it started with startBoundSlice",
  "tooling/gate/affinity.ts": "a cpuset scope bound and ordered to its launcher",
  "tooling/gate/affinity/main.ts": "launches the bound cpuset scope from affinity.ts, carrying the gate lock descriptor",
  "tooling/gate/tooling-load.ts": "a scope in the slice it started with startBoundSlice",
  "tooling/gate/tooling-runner.ts": "a scope in the slice it started with startBoundSlice",
  "tooling/gate/scopes/step-scope.ts": "the supervisor's scope in the slice it started with startBoundSlice",
  "tooling/gate/rust-test-measurement.ts": "a scope in the slice it started with startBoundSlice, bound to its launcher",
  "tooling/full-check/measure-command.ts": "a run's unit in the slice it started with startBoundSlice",
  "tooling/full-check/unit.ts": "the full check's rank slice",
  "tooling/full-check/background.ts": "a controller-owned background unit, in the enclosing tooling slice when supplied or the full-check rank hierarchy",
  "tooling/full-check/bench-session.ts": "a session bound and ordered to its measurement owner",
  "tooling/landing/check-command.ts": "rerun uses rankedScopeArgs to bind the new scope to the launcher",
  "tooling/landing/worker-proof.ts": "the proof uses rankedScopeArgs to bind the new scope to the launcher",
  "tooling/landing/queue.ts": "the landing's rank slice",
  "tooling/gate/run-temporary-lifetime.ts": "the run temporary backstop joins its owner unit's own slice through requirePlacement('join'), so that slice's stop waits for its ExecStopPost (#1586)",
  "tooling/gate/run-temporary-placement.ts": "reads exact systemd unit placement; places nothing",
  "tooling/gate/shell-commands.ts": "names systemd-run's option; places nothing",
  "tooling/gate/test-timing-reviewed.ts": "quotes reviewed test source; places nothing",
};

const RULE = "tooling/gate/slice-placers.ts";
const test = (file: string) => /\.test\.[cm]?[jt]s$|-fixture\.[cm]?[jt]s$/.test(file);
const placement = /--slice(?:=|\b(?!\d))|\bSlice=|["']Slice["']|\b(?:scopeArgs|rankedScopeArgs|startBoundSlice|toolingSliceArgs)\s*\(/;

/** A slice placement in `source` (at `file`, relative to the root) outside the reviewed placers. */
export function slicePlacementProblems(file: string, source: string): string[] {
  if (test(file) || file === RULE || file in PLACERS || !placement.test(source)) return [];
  return [`${file}: places work in a named slice; place it through bound-slice.ts's requirePlacement or startBoundSlice, account for the run temporary handoff, and list the file in ${RULE} (#1369, #1587)`];
}
