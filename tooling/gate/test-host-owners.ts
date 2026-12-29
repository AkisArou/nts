// Authority belongs to a module, never to a line copied into an exception list.
// These are live adapters with an explicit observation/environment interface.
import type {HostReadKind,LiveFormKind} from './test-host-audit.ts';
export const HOST_READ_OWNERS: Readonly<Record<string,{reason:string;kinds:readonly HostReadKind[];generatedKinds?:readonly HostReadKind[]}>> = {
  'tooling/gate/user-manager.ts':{reason:'Owns systemd user-manager calls and classifies unanswered operations.',kinds:['user-manager']},
  'tooling/gate/host-observations.ts':{reason:'Complete resource capability; fixtures cannot fill a missing field from the host.',kinds:['disk','machine','kernel','clock']},
  'tooling/differential/file-lock.ts':{reason:'The descriptor acquisition retry budget uses the same real monotonic time as flock, including during simulated admission.',kinds:['clock']},
  'tooling/gate/cgroup-read-audit.ts':{reason:'Cgroup path-prefix matching in source data, with no native reads. The separate fs-read rule still checks this module.',kinds:['kernel']},
  'tooling/gate/check-stream.ts':{reason:'Unix socket binding through the runner-owned temporary directory descriptor at /proc/<self>/fd/<acquired-fd>; no process discovery, host sampling or admission facts.',kinds:['kernel']},
  'tooling/gate/cgroup-files-fixture.ts':{reason:'Complete supplied cgroup file adapter for the admission CLI race. Only the synthetic scope is substituted; unrelated native ownership paths retain live safety observations.',kinds:[],generatedKinds:['kernel']},
  'tooling/gate/rust-child-loader.ts':{reason:'Only the stopped image executable through /proc/<tid>/exe after the native task mount/root fence. Captured exec environment supplies loader facts; the explicit canonical launch environment supplies host tools. One owned persistent helper, never analysis-time lookup or admission.',kinds:['kernel','environment']},
  'tooling/gate/active-process.ts':{reason:'Command observations and process-group birth identity; fixture observations replace the entire sampler.',kinds:['kernel']},
  'tooling/differential/process-stat/main.ts':{reason:'The one reader and strict parser of process and task stat records, with fs captured at load for the sealed oracle child; callers choose their unreadable-record policy explicitly.',kinds:['kernel']},
  'tooling/gate/process-group.ts':{reason:'Birth identity and signalling for a detached child captured directly at spawn; no discovered process gains signal authority.',kinds:['kernel']},
  'tooling/landing/tree-users.ts':{reason:'Read-only tree ownership by process UID, birth, cgroup, cwd, executable and open descriptors. Controls supply a complete proc tree or explicitly select live kernel ownership; no signalling authority.',kinds:['kernel']},
  'tooling/gate/scopes/memory-limits.ts':{reason:'Only memory.max, memory.high, memory.swap.max, memory.events and memory.events.local of created or named worker scopes and their enclosing limits, for physical verification and kill attribution; never admission or unrelated host state.',kinds:['kernel']},
  'tooling/gate/scopes/cpu-limits.ts':{reason:'Identity-fenced cpu.max, cpu.stat and cpu.weight of one acquired cgroup (an experiment scope, or a ranked unit under a kernel control); a complete supplied observation replaces every read and identity, with no fallback. Never gate admission or verdict policy.',kinds:['kernel']},
  'tooling/gate/ranks.ts':{reason:'Own cgroup ancestry for physical OOM placement, and OOM adjustment of this process or a named unit under a live kernel control.',kinds:['kernel']},
  'tooling/gate/measurement.ts':{reason:'MeasurementIO owns CPU quietness observations; controls supply the complete IO.',kinds:['kernel','clock']},
  'tooling/gate/affinity/main.ts':{reason:'Affinity command forwards the explicitly owned gate tree-lock descriptor across scope entry.',kinds:['environment']},
  'tooling/gate/host-environment.ts':{reason:'Canonical host capability selection and owned child temporary handoffs; no image preparation.',kinds:['environment']},
  'tooling/gate/canonical-environment.ts':{reason:'Canonical environment construction and named production capabilities.',kinds:['environment','clock']},
  'tooling/gate/lean-process.ts':{reason:'Its own process restarting lean: the launcher environment it was started with, the compile cache added, and its one-start restart marker, removed before any child.',kinds:['environment']},
  'tooling/differential/oracle-seal/main.ts':{reason:'Immutable run-seal authentication and its hit telemetry; no clock value decides a seal verdict.',kinds:['clock']},
  'tooling/gate/test-host-bootstrap.ts':{reason:'Adversarial launcher input goes through the allowlist before grants enter a test worker.',kinds:['environment']},
  'tooling/gate/test-environment.ts':{reason:'Fixture allowlist, private state and named handoffs.',kinds:['environment']},
  'tooling/gate/cache-capabilities.ts':{reason:'A named cache grant is required before any production resolver.',kinds:[]},
  'tooling/gate/cache-environment.ts':{reason:'Production account cache locations; fixture nesting copies declared names only.',kinds:[]},
  'tooling/gate/cargo.ts':{reason:'Cargo configuration discovery and before/after refusal; the declared complete cache remains shared.',kinds:['environment']},
  'tooling/gate/test-wait.ts':{reason:'Readiness barrier hang guards report an unfinished measurement, never an assertion result.',kinds:['clock']},
  'tooling/gate/test-unit-guard.ts':{reason:'Kernel work and thread state of one acquired transient fixture unit, plus setup activity of its direct launcher. The payload retains its complete private host observations.',kinds:['kernel']},
  'tooling/gate/process-stat-audit.test.ts':{reason:'Process stat path strings are mutation inputs to the audit, never executed.',kinds:[],generatedKinds:['kernel']},
  'tooling/gate/test-host-audit.test.ts':{reason:'Unsafe source strings are mutation inputs to the audit, never executed.',kinds:[],generatedKinds:['disk','machine','kernel','clock','environment','user-manager','date','deadline','live-observation']},
};

/**
 * The named opt-in of a kernel-wiring control: a test file whose subject is a
 * live reader itself, so it selects live host observations or a wall bound on
 * purpose. Every other test supplies its observations (AGENTS.md); its live
 * forms are debt in test-live-debt.json, which may only shrink. An entry names
 * the forms it uses and why the kernel, not the test's own observations, is
 * the subject; an entry whose file no longer uses a form it names is stale.
 */
export const KERNEL_WIRING_TESTS: Readonly<Record<string,{reason:string;kinds:readonly Exclude<LiveFormKind,'date'>[]}>> = {
  'tooling/gate/host-observations.test.ts':{reason:'Tests the live readers of the capability itself: the live own-scope peak meter and live cgroup charge against a real bounded child scope, and refusal of malformed live selectors.',kinds:['live-observation']},
  'tooling/gate/scopes/cpu-accounting.test.ts':{reason:'Kernel CPU accounting of retained scopes: the real cgroup cpu.stat of a CPU-burning descendant is the measured subject.',kinds:['live-observation']},
};
