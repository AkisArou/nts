import assert from "node:assert/strict";
import {PROGRAM_PARTIALS, programDisagreements, type ProgramDisagreement} from "../gate/verdict-policy.ts";
import {pendingLine} from "../records/pending.ts";
import {Outcome, pendingRun} from "./check-report.ts";
import type {CheckRefusal, DecodedCheck} from "./check-report-types.ts";
import type {FailureRow} from "../gate/failure-identity.ts";
import {comparisonFailureRows, incompleteComparison, withinScopedFailures} from "./comparison-failures.ts";
import {recordPath} from "./oracle-records.ts";

// Source plans preserve these deliberate lowering boundaries as measured Node
// populations without compiled bindings. Each allowance covers only that verdict.
const UNAVAILABLE_ALLOWED = new Set(["array-from-unsupported", "calls",
  "enum-reverse-map-unsupported", "generic-classes-unsupported",
  "mathops-unsupported", "using-unsupported"]);

type Declines = {unavailable: number; runtime_declined: number};
type ExampleVerdict = {
  kind: "ok" | "bare" | "no" | "unavailable" | "pending" | "unmeasured";
  detail?: string;
  /** Decided by a pending fixture's compiled run alone, before its record. */
  beforeRecord?: true;
} | {kind: "partial"; detail: string; declines: Declines; beforeRecord?: true};

const declineKinds = ["unavailable", "runtime_declined"] as const;
const describeDeclines = (declines: Declines) => [
  ...(declines.runtime_declined > 0 ? [`${declines.runtime_declined} runtime declines`] : []),
  ...(declines.unavailable > 0 ? [`${declines.unavailable} calls without compiled bindings`] : []),
];

// A pending fixture is not compared with node until the full check records
// it, but what its compiled run decided alone no record can change: a decline
// or an unbound call means it cannot agree on every case, and an abort fails.
// A stop never reaches here: it decodes as a recorded run's stop does
// (decodeCheck), a case timeout as a TIMEOUT verdict and any other stop as an
// instrument hold. Judging the rest here puts the verdict on the landing that
// adds the fixture, not on the records commit after it.
function pendingVerdict(name: string, record: DecodedCheck): ExampleVerdict {
  const fixture = `tests/programs/${name}`;
  const pending: ExampleVerdict = {kind: "pending", detail: pendingLine(fixture, recordPath(fixture))};
  const judged = pendingRun(record.report);
  if (!judged || judged.verdict === "clean") return pending;
  const {run} = judged, unrecorded = "not compared with node until recorded";
  const of = `of ${run.expected} compiled cases; ${unrecorded}`;
  switch (judged.verdict) {
    case "aborted": return {kind: "no", beforeRecord: true, detail: `the compiled program aborted before its record: ${record.report!.aborts[0]!.slice(0, 90)}`};
    case "not_measured": return assert.fail(`${fixture}: a stopped pending run decodes as not measured, never as pending`);
    case "all_declined": return {kind: "unmeasured", beforeRecord: true, detail: `no case can be checked: every case declined, ${of}`};
    case "all_unavailable": return {kind: "unavailable", beforeRecord: true, detail: `${run.unavailable} calls without compiled bindings, ${of}`};
    case "partial": return {kind: "partial", beforeRecord: true, declines: run,
      detail: describeDeclines(run).join(" / ") + ` ${of}`};
  }
}

// The text projection and the gate share the classifier. The old shell
// classifier matched it on LLVM, LLVM+RC, and JVM at 81ca51a21, including a
// hypot sabotage and a frontend that failed to start. Keep unmeasured
// outcomes out of the measured failures and the floor.
export function exampleVerdict(name: string, record: DecodedCheck): ExampleVerdict {
  switch (record.outcome) {
    case Outcome.AGREES: return {kind: "ok"};
    case Outcome.PARTIAL: {
      if (!record.declined) return {kind: "ok"};
      const unavailable = record.unavailable ?? 0;
      const declines = {unavailable, runtime_declined: record.report?.counts?.runtime_declined ?? record.declined - unavailable};
      return {kind: "partial", declines, detail: [
        ...describeDeclines(declines),
        `${record.checked} of ${record.expected} compared`,
      ].join(", ")};
    }
    // Classes and type-only exports can leave nothing for this comparison to
    // drive. A scalar export with unavailable lowering still has a Node population.
    case Outcome.NOTHING: return {kind: "bare"};
    case Outcome.PENDING: return pendingVerdict(name, record);
    case Outcome.UNAVAILABLE:
      return {kind: "unavailable", detail: `${record.unavailable} calls without compiled bindings; ${record.expected} Node calls measured`};
    case Outcome.DISAGREES:
    case Outcome.ABORTED:
    case Outcome.BACKEND_DECLINED:
    case Outcome.INVALID_HIR:
    case Outcome.NO_TYPECHECK:
      return {kind: "no"};
    case Outcome.TIMEOUT:
      return {kind: "no", detail: `timed out (${record.timeout!.stage}): ${record.timeout!.reason.slice(0, 90)}`};
    default:
      // A missing installed workspace (TS2307 or TS6059, as in
      // tests/programs/library) cannot say whether the fixture regressed.
      return {kind: "unmeasured", detail: record.outcome === Outcome.ALL_DECLINED
        ? "no case was checked: every case declined" : record.first.slice(0, 90)};
  }
}

// A pending fixture compared nothing with node, so it cannot count toward the floor.
const passes = ({kind, beforeRecord}: ExampleVerdict) => (kind === "ok" || kind === "partial") && !beforeRecord;

type PartialPolicy = {
  limits: ReadonlyMap<string, number>;
  sourceRoots: ReadonlyMap<string, readonly RefusalDiagnostic[]>;
};
type RefusalDiagnostic = Pick<CheckRefusal, "code" | "message">;
type ExampleRow = {name: string; record: DecodedCheck} & ExampleVerdict;
type PartialRow = Extract<ExampleRow, {kind: "partial"}>;

const rootKey = ({code, message}: RefusalDiagnostic) => JSON.stringify([code, message]);
const cascadeCode = (code: string) => code === "NTS1003" || code === "NTS1005";

/** Match by diagnostic and multiplicity, so a backend cannot spend another root's allowance. */
function preparedRoots(record: DecodedCheck, sourceRoots: readonly RefusalDiagnostic[]) {
  const remaining = new Map<string, number>();
  for (const root of sourceRoots) {
    const key = rootKey(root);
    remaining.set(key, (remaining.get(key) ?? 0) + 1);
  }
  const additional: string[] = [];
  let matched = 0;
  for (const diagnostic of record.refusals) {
    const key = rootKey(diagnostic), occurrences = remaining.get(key) ?? 0;
    if (diagnostic.stage === "lowering" && occurrences > 0) {
      matched++;
      remaining.set(key, occurrences - 1);
    } else if (diagnostic.stage !== "lowering" || remaining.has(key) || !cascadeCode(diagnostic.code)) {
      additional.push(key);
    }
  }
  return {count: matched + additional.length, matched, additional};
}

function partialFailure(row: PartialRow, backend: string, policy: PartialPolicy, log: (line: string) => void,
  error: (line: string) => void): FailureRow | undefined {
  const {name, declines, record} = row;
  const fail = (reason: string, ...identity: string[]): FailureRow => {
    error(`  ^ ${name} lost coverage${row.beforeRecord ? " before its oracle record" : ""}: ${reason}`);
    return ["partial-coverage", `tests/programs/${name}`, backend, ...identity];
  };
  const limit = policy.limits.get(name);
  if (limit !== undefined && declines.unavailable > 0) {
    const source = policy.sourceRoots.get(name);
    assert(source, `${name}: missing source refusal observation`);
    const {count, matched, additional} = preparedRoots(record, source);
    if (count > limit || additional.length || matched === 0) {
      return fail(`${count} prepared refusal roots, registered limit ${limit}, ${matched} match the source` +
        (additional.length ? `; additional diagnostics: ${additional.join(", ")}` : ""),
      "refusal-roots", String(count), String(limit), String(matched), ...additional.sort());
    }
    log(`  ${name}: ${count} prepared refusal roots match tooling/gate/example-refusals (limit ${limit})`);
    if (count < limit) log(`  ^ ${name} has ${count} prepared refusal roots, down from ${limit} — lower the count in tooling/gate/example-refusals`);
    if (!declines.runtime_declined) return;
  }
  const residue = PROGRAM_PARTIALS.get(name);
  const remaining = limit !== undefined ? {...declines, unavailable: 0} : declines;
  const outside = declineKinds.filter(kind => remaining[kind] > (residue?.kind === kind ? residue.count : 0));
  if (outside.length) {
    return fail(`${describeDeclines(remaining).join(", ")}; ${residue
      ? `#${residue.task} allows ${residue.count} ${residue.kind === "unavailable" ? "calls without bindings" : "runtime declines"}`
      : "no matching allowance"}`,
    ...outside.flatMap(kind => [kind, String(remaining[kind])]));
  }
  if (residue && remaining[residue.kind] < residue.count) {
    log(`  ^ ${name} has ${remaining[residue.kind]} ${residue.kind === "unavailable" ? "calls without bindings" : "runtime declines"}, down from ${residue.count} — remove or lower its entry in tooling/gate/verdict-policy.ts`);
  }
  return;
}

/**
 * Whether a failing row fails only as its allowance says. A name-only entry
 * allows any completed failure; a scoped one allows only the failure
 * identities it lists, so a timeout or another refusal stays red.
 */
export function withinAllowance(backend: string, name: string, record: DecodedCheck, entry: ProgramDisagreement): boolean {
  return typeof entry === "string" || withinScopedFailures(backend, name, record, entry.failures);
}

export function backendExamples(
  examples: readonly (readonly [string, DecodedCheck])[],
  policy: {backend: string; floor: number; label: string; disagreements?: Readonly<Record<string, ProgramDisagreement>>} & PartialPolicy,
  log: (line: string) => void, error: (line: string) => void,
): {status: 0 | 1; failures?: FailureRow[]; completedFailures: number} {
  const rows: ExampleRow[] = examples.map(([name, record]) => ({name, record, ...exampleVerdict(name, record)}));
  const withKind = (kind: ExampleVerdict["kind"]) => rows.filter(row => row.kind === kind);
  const partial = rows.filter((row): row is PartialRow => row.kind === "partial");
  const unavailable = withKind("unavailable"), unmeasured = withKind("unmeasured");
  const bare = withKind("bare").length, passed = rows.filter(passes).length, behind = withKind("no");
  const printDetail = (details: typeof rows, heading: string) => {
    if (details.length) log(`  ${details.length} ${heading}:`);
    for (const row of details) log(`    ${row.name}  ${row.detail ?? ""}`);
  };
  log(`  ${passed} of ${passed + behind.length} examples agree with node ${policy.label}`);
  if (bare) log(`  ${bare} compared nothing`);
  printDetail(unavailable, "Node populations measured without compiled bindings");
  printDetail(partial, "compared only part of their cases");
  const pending = withKind("pending");
  if (pending.length) log(`  ${pending.length} not compared until the full check records them:`);
  for (const row of pending) log(`    ${row.detail}`);
  // A floor alone can absorb a wrong answer as the corpus grows. The LLVM
  // floor of 327 hid a hypot sabotage on 2026-09-27. Exact agreement permits
  // only named allowances, and clearing one is progress.
  const allowed = policy.disagreements ?? programDisagreements(policy.backend);
  const named = (row: typeof rows[number]) => Object.hasOwn(allowed, row.name);
  const outside = behind.filter(row => named(row) && !withinAllowance(policy.backend, row.name, row.record, allowed[row.name]!));
  const unexpected = behind.filter(row => !named(row) || outside.includes(row));
  const exposed = unavailable.filter(row => !UNAVAILABLE_ALLOWED.has(row.name));
  const failed = [...unexpected, ...exposed];
  const losses = partial.flatMap(row => {
    const failure = partialFailure(row, policy.backend, policy, log, error);
    return failure ? [failure] : [];
  });
  const completedFailures = failed.length + losses.length;
  if (unmeasured.length) {
    printDetail(unmeasured, "could not be measured, so the floor below says nothing");
    return {status: 1, completedFailures};
  }
  const names = (items: typeof rows) => items.map(row => row.name).join(" ");
  if (exposed.length) error(`  ^ unrecorded unavailable source bindings: ${names(exposed)}`);
  for (const row of rows.filter(row => UNAVAILABLE_ALLOWED.has(row.name) && row.kind !== "unavailable"))
    log(`  ^ ${row.name} no longer has an all-unavailable population: review its named boundary`);
  if (behind.length) log(`  not agreeing: ${names(behind)}`);
  for (const row of withKind("ok").filter(row => PROGRAM_PARTIALS.has(row.name)))
    log(`  ^ ${row.name} compares every case now — remove or lower its entry in tooling/gate/verdict-policy.ts`);
  const belowFloor = passed < policy.floor;
  if (belowFloor) error(`  ^ fell from ${policy.floor} to ${passed}`);
  const behindNames = new Set(behind.map(row => row.name)), outsideNames = new Set(outside.map(row => row.name));
  for (const name of Object.keys(allowed))
    log(outsideNames.has(name) ? `  ^ ${name} fails outside the failures its allowance names in tooling/gate/verdict-policy.ts`
      : behindNames.has(name) ? `  allowed not to agree, and named here: ${name}`
      : `  ^ ${name} agrees now (or is gone): remove its allowance in tooling/gate/verdict-policy.ts`);
  if (unexpected.length) {
    error(`  ^ not agreeing, and not allowed by name: ${names(unexpected)} --`);
    error("    This step requires exact agreement. Each exception must be named so the floor cannot hide a new disagreement.");
  }
  // The floor has no fixture identity. A failure frame must cover the whole verdict.
  if (belowFloor) return {status: 1, completedFailures};
  if (completedFailures) {
    if (rows.some(row => incompleteComparison(row.record))) return {status: 1, completedFailures};
    const failures = comparisonFailureRows(policy.backend, failed.map(({name, record}) => ({fixture: `tests/programs/${name}`, record})));
    return {status: 1, failures: failures && [...failures, ...losses], completedFailures};
  }
  // An untracked fixture once raised the JVM floor from 203 to 204. Its
  // disappearance made the same committed tree red. Only committed runs set floors.
  if (passed > policy.floor) log(`  ^ raise the floor in tooling/gate/all.sh to ${passed} once the measured fixtures are committed`);
  return {status: 0, completedFailures};
}
