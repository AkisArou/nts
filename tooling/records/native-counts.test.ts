import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { testScratch } from "../gate/test-scratch.ts";
import { UNSTEADY_LIMIT, changeBasisPoints, compareCounts, movedRows, parseCountSnapshot, perOp, pruneSnapshots, readCountAcceptances, readSnapshots, serializeCountSnapshot, storedRevisions,
  verdictOf, writeSnapshots, type CountAcceptance, type CountObservation, type CountSnapshot, type CountVerdict } from "./native-counts.ts";

const BASE = "a".repeat(40), NOW = "b".repeat(40), OLDER = "c".repeat(40);
const SOURCE = "1".repeat(64), DRIVER = "2".repeat(64), OTHER = "3".repeat(64);
const fib = "benchmarks/cases/fib", loop = "benchmarks/cases/loop";

function base(rows: Record<string, { instructions: number; reps: number; commit?: string; source?: string; driver?: string }>, backend: "c" | "llvm" = "c"): CountSnapshot {
  return { metadata: { version: 1, backend, revision: BASE }, rows: Object.entries(rows).map(([path, row]) => ({ path, value: {
    source: row.source ?? SOURCE, driver: row.driver ?? DRIVER, commit: row.commit ?? BASE, instructions: row.instructions, reps: row.reps } })) };
}
const identities = (...paths: string[]) => new Map(paths.map(path => [path, { source: SOURCE, driver: DRIVER }]));
const counted = (instructions: number, reps = 10): CountObservation => ({ kind: "counted", instructions, reps });
/** Compared with every moved row's repeat agreeing with its first count, unless `repeats` says otherwise. */
function compare(snapshot: CountSnapshot | null, observations: Record<string, CountObservation>, ids = identities(...Object.keys(observations)), repeats: Record<string, CountObservation> = observations) {
  return compareCounts({ backend: "c", base: snapshot, revision: NOW, identities: ids, observations: new Map(Object.entries(observations)), repeats: new Map(Object.entries(repeats)), band: 1 });
}

test("a rise past the band is red, and nothing of the run is accepted", () => {
  // 1,000,000 per op to 1,000,200: +2 bp against a 1 bp band.
  const result = compare(base({ [fib]: { instructions: 10_000_000, reps: 10 } }), { [fib]: counted(10_002_000) });
  assert.equal(result.rose.length, 1);
  assert.match(result.rose[0]!.text, /1000000 -> 1000200 per op \(\+2 bp, band 1 bp/);
  assert.equal(verdictOf([result]), "fail");
});

const towers = "benchmarks/cases/awfy-towers";
const evidence = "retained count run with an agreeing repeat\n";
const approval: CountAcceptance = {
  path: towers, backend: "llvm", instructions: 657_380, reps: 1, source: SOURCE, driver: DRIVER, commit: OLDER,
  evidence: "~/.cache/nts-scratch/1337/core.log", sha256: createHash("sha256").update(evidence).digest("hex"),
  decision: "towers decision", issue: 1337,
};

function approvalInput() {
  return {
    backend: "llvm" as const, base: base({ [towers]: { instructions: 100_604_682, reps: 154 } }, "llvm"),
    revision: NOW, identities: identities(towers), observations: new Map([[towers, counted(101_236_528, 154)]]),
    repeats: new Map([[towers, counted(101_236_531, 154)]]), band: 1, acceptances: [approval],
    readEvidence: (path: string) => { assert.equal(path, approval.evidence); return Buffer.from(evidence); },
  };
}

test("the approved reproduced rise becomes the new baseline and its verified receipt outlives later drops", t => {
  const input = approvalInput(), accepted = compareCounts(input);
  assert.equal(verdictOf([accepted]), "pass");
  assert.match(accepted.acceptedRises[0]!.text, /657380 per op .*approval #1337/);
  assert.deepEqual(accepted.snapshot.rows, [{ path: towers, value: {
    source: SOURCE, driver: DRIVER, commit: NOW, instructions: 101_236_528, reps: 154,
  } }]);
  const { snapshot, ...comparison } = accepted;
  const store = testScratch(t, "native-counts-absorbed");
  const directory = writeSnapshots(store, [{ ...base({}), metadata: { version: 1, backend: "c", revision: NOW } }, snapshot],
    { version: 1, revision: NOW, base: BASE, verdict: "pass", backends: [comparison], walls: {} });
  const verified = readSnapshots(directory);
  const lower = new Map([[towers, counted(100_604_682, 154)]]);
  const next = compareCounts({ ...input, base: verified.snapshots.get("llvm")!, absorbed: verified.verdict!.backends[0]!.absorbed,
    observations: lower, repeats: lower });
  assert.equal(verdictOf([next]), "pass");
  assert.deepEqual(next.absorbed, accepted.absorbed);
  assert.deepEqual(next.absorbedAcceptances.map(line => line.path), [towers]);
  assert.match(next.absorbedAcceptances[0]!.text, /approval #1337 .*absorbed by verified's snapshot and removable/);
  assert.equal(next.dropped.length, 1);
  const riseAgain = compareCounts({ ...input, base: next.snapshot, absorbed: next.absorbed });
  assert.equal(verdictOf([riseAgain]), "fail");
  assert.equal(riseAgain.rose.length, 1);
  const retired = compareCounts({ ...input, base: next.snapshot, absorbed: next.absorbed, acceptances: [], observations: lower, repeats: lower });
  assert.equal(verdictOf([retired]), "pass");
  assert.deepEqual(retired.absorbed, []);
});

test("an approval covers an observation or repeat at the upper edge of the column's band", () => {
  const input = { ...approvalInput(), band: 2, acceptances: [{ ...approval, instructions: 660_000 }] };
  const atApproval = new Map([[towers, counted(660_000 * 154, 154)]]);
  const atEdge = new Map([[towers, counted(660_132 * 154, 154)]]);
  for (const [observations, repeats] of [[atEdge, atApproval], [atApproval, atEdge]] as const) {
    const result = compareCounts({ ...input, observations, repeats });
    assert.equal(verdictOf([result]), "pass");
    assert.deepEqual(result.acceptedRises.map(line => line.path), [towers]);
    assert.deepEqual(result.droppedAcceptances, []);
  }
});

test("an observation or repeat past the approval's band drops it and makes the rise red", () => {
  const input = { ...approvalInput(), band: 2, acceptances: [{ ...approval, instructions: 660_000 }] };
  const atEdge = new Map([[towers, counted(660_132 * 154, 154)]]);
  const pastEdge = new Map([[towers, counted(660_132 * 154 + 1, 154)]]);
  for (const [observations, repeats] of [[pastEdge, atEdge], [atEdge, pastEdge]] as const) {
    const result = compareCounts({ ...input, observations, repeats });
    assert.equal(verdictOf([result]), "fail");
    assert.deepEqual(result.rose.map(line => line.path), [towers]);
    assert.deepEqual(result.acceptedRises, []);
    assert.deepEqual(result.droppedAcceptances.map(line => line.cause), ["count"]);
    assert.match(result.droppedAcceptances[0]!.text, /approval #1337 .*exceeds the approved count by more than the 2 bp band/);
  }
});

for (const { backend, approved, reps, before, observed, repeat, above } of [
  { backend: "c", approved: { instructions: 100_047_907, reps: 65_248 }, reps: 65_333,
    before: 100_049_056, observed: 100_179_736, repeat: 100_179_725, above: 100_198_278 },
  { backend: "llvm", approved: { instructions: 100_048_422, reps: 65_036 }, reps: 65_121,
    before: 100_047_690, observed: 100_177_935, repeat: 100_177_931, above: 100_199_218 },
] as const) {
  const path = "benchmarks/cases/event-state";
  const input = {
    ...approvalInput(), backend, base: base({ [path]: { instructions: before, reps } }, backend),
    identities: identities(path), acceptances: [{ ...approval, path, backend, ...approved }],
  };
  test(`${backend} event-state's recorded count is within the exact approval's band`, () => {
    const result = compareCounts({ ...input, observations: new Map([[path, counted(observed, reps)]]),
      repeats: new Map([[path, counted(repeat, reps)]]) });
    assert.equal(verdictOf([result]), "pass");
    assert.deepEqual(result.acceptedRises.map(line => line.path), [path]);
  });
  test(`${backend} event-state still fails about 2 bp above the exact approval`, () => {
    const counts = new Map([[path, counted(above, reps)]]);
    const result = compareCounts({ ...input, observations: counts, repeats: counts });
    assert.equal(verdictOf([result]), "fail");
    assert.deepEqual(result.rose.map(line => line.path), [path]);
    assert.deepEqual(result.droppedAcceptances.map(line => line.cause), ["count"]);
  });
}

test("an approval requires a repeat and only covers its own cell", () => {
  const input = approvalInput();
  assert.equal(verdictOf([compareCounts({ ...input, repeats: new Map() })]), "held");
  const otherBackend = compareCounts({ ...input, backend: "c", base: { ...input.base, metadata: { ...input.base.metadata, backend: "c" } } });
  assert.equal(verdictOf([otherBackend]), "fail");
  assert.equal(otherBackend.rose[0]?.path, towers);
  assert.deepEqual(otherBackend.acceptedRises, []);
  const otherRow = compareCounts({ ...input, base: { ...input.base, rows: [...input.base.rows, { path: loop, value: input.base.rows[0]!.value }] },
    identities: identities(towers, loop), observations: new Map([...input.observations, [loop, input.observations.get(towers)!]]),
    repeats: new Map([...input.repeats, [loop, input.repeats.get(towers)!]]) });
  assert.equal(verdictOf([otherRow]), "fail");
  assert.deepEqual(otherRow.rose.map(line => line.path), [loop]);
  assert.deepEqual(otherRow.acceptedRises.map(line => line.path), [towers]);
});

test("a changed identity or damaged or missing evidence makes the approval red by name", t => {
  const input = approvalInput();
  for (const changed of ["source", "driver"] as const) {
    const result = compareCounts({ ...input, identities: new Map([[towers, { source: SOURCE, driver: DRIVER, [changed]: OTHER }]]) });
    assert.equal(verdictOf([result]), "fail");
    assert.deepEqual(result.droppedAcceptances.map(line => line.path), [towers]);
    assert.match(result.droppedAcceptances[0]!.text, new RegExp(`approval #1337 .*${changed} identity changed`));
  }
  const file = join(testScratch(t, "native-counts-evidence"), "core.log");
  const readEvidence = () => readFileSync(file);
  writeFileSync(file, evidence);
  assert.equal(verdictOf([compareCounts({ ...input, readEvidence })]), "pass");
  writeFileSync(file, evidence + "edited\n");
  const withinBand = new Map([[towers, counted(657_381 * 154, 154)]]);
  const bad = compareCounts({ ...input, observations: withinBand, repeats: withinBand, readEvidence });
  assert.equal(verdictOf([bad]), "fail");
  assert.match(bad.droppedAcceptances[0]!.text, /approval #1337 .*core\.log has SHA-256 .*expected/);
  assert.deepEqual(bad.rose, []);
  assert.deepEqual(bad.acceptedRises, []);
  const higher = new Map([[towers, counted(657_446 * 154, 154)]]);
  const higherWithBadEvidence = compareCounts({ ...input, observations: higher, repeats: higher, readEvidence });
  assert.deepEqual(higherWithBadEvidence.rose.map(line => line.path), [towers]);
  assert.deepEqual(higherWithBadEvidence.droppedAcceptances.map(line => line.cause), ["evidence", "count"]);
  rmSync(file);
  const missing = compareCounts({ ...input, readEvidence });
  assert.equal(verdictOf([missing]), "fail");
  assert.match(missing.droppedAcceptances[0]!.text, /approval #1337 .*cannot read evidence .*core\.log/);
  assert.deepEqual(missing.rose, []);
});

test("absent and unselected cases have one inert approval finding and read no evidence", () => {
  const input = approvalInput(), both = new Set([towers, loop]), other = new Set([loop]);
  const observations = new Map([[loop, counted(100, 1)]]);
  const readEvidence = () => { throw new Error("an inert approval must not read its evidence"); };
  for (const [cases, ownerCases, note] of [
    [other, other, "case absent from the policy's tree; removable"],
    [other, both, "case absent from the measured tree"],
    [both, both, "case not selected"],
  ] as const) {
    const result = compareCounts({ ...input, base: null, identities: identities(loop), observations, readEvidence,
      approvalScope: { cases, ownerCases } });
    assert.equal(verdictOf([result]), "pass");
    assert.deepEqual(result.droppedAcceptances, []);
    assert.deepEqual(result.acceptedRises, []);
    assert.deepEqual(result.inertAcceptances.map(line => line.path), [towers]);
    assert.ok(result.inertAcceptances[0]!.text.includes("approval #1337"));
    assert.ok(result.inertAcceptances[0]!.text.endsWith(note));
  }
});

test("a selected, present case is still a failure when the approved backend loses its count", () => {
  const input = approvalInput(), cases = new Set([towers]);
  const result = compareCounts({ ...input, approvalScope: { cases, ownerCases: cases },
    observations: new Map([[towers, { kind: "absent", reason: "runtime abort" }]]) });
  assert.equal(verdictOf([result]), "fail");
  assert.deepEqual(result.inertAcceptances, []);
  assert.deepEqual(result.acceptedRises, []);
  assert.match(result.lost[0]!.text, /no count now: runtime abort/);
});

test("malformed acceptance data refuses the entire named file", t => {
  const file = join(testScratch(t, "native-count-acceptances"), "acceptances.json");
  const record = { version: 1, acceptances: [approval] };
  writeFileSync(file, JSON.stringify(record));
  assert.deepEqual(readCountAcceptances(file), [approval]);
  for (const [invalid, detail] of [
    [{ ...record, version: 2 }, /unsupported acceptance version/],
    [{ ...record, unexpected: true }, /acceptance file has fields/],
    [{ ...record, acceptances: [approval, { ...approval, unknown: true }] }, /acceptance 2 has fields/],
    [{ ...record, acceptances: [approval, { ...approval, issue: 42 }] }, /duplicate acceptance/],
    [{ ...record, acceptances: [{ ...approval, instructions: 657_380.5 }] }, /approved instructions is not a positive whole number/],
    [{ ...record, acceptances: [{ ...approval, reps: 0 }] }, /approved repetitions is not a positive whole number/],
  ] as const) {
    writeFileSync(file, JSON.stringify(invalid));
    assert.throws(() => readCountAcceptances(file), (error: Error) => error.message.includes(file) && detail.test(error.message));
  }
});

test("event-state compares equal work and still detects one extra instruction per event", () => {
  const event = "benchmarks/cases/event-state";
  const instructions = 97_546_656, reps = 60_167;
  const was = base({ [event]: { instructions, reps } });
  const stable = { [event]: counted(97_547_601, reps) };
  assert.equal(compare(was, stable).kept, 1);
  const rise = { [event]: counted(instructions + reps, reps) };
  assert.equal(verdictOf([compare(was, rise)]), "fail");
  assert.equal(compare(was, rise).rose[0]?.path, event);

  const differentWork = { [event]: counted(104_078_840, 64_170) };
  const ids = identities(event);
  assert.deepEqual(movedRows({ base: was, identities: ids, observations: new Map(Object.entries(differentWork)), band: 1 }), []);
  const candidate = compare(was, differentWork);
  assert.equal(verdictOf([candidate]), "held");
  assert.deepEqual(candidate.held, [{ path: event, text: "candidate counted 64170 repetitions; base requires 60167" }]);
  const repeat = compare(was, rise, ids, differentWork);
  assert.equal(verdictOf([repeat]), "held");
  assert.deepEqual(repeat.held, [{ path: event, text: "repeat counted 64170 repetitions; base requires 60167" }]);

  const absent = compare(was, { [event]: { kind: "absent", reason: "refused" } });
  assert.equal(verdictOf([absent]), "fail");
  assert.match(absent.lost[0]!.text, /no count now: refused/);
});

test("a repeat triggered by one backend validates the other backend's work size", () => {
  const path = "benchmarks/cases/str-compare";
  const ids = identities(path);
  const cBase = base({ [path]: { instructions: 100_659_526, reps: 703 } });
  const llvmBase = base({ [path]: { instructions: 100_082_979, reps: 705 } }, "llvm");
  const firstC = counted(100_659_772, 703), firstLlvm = counted(99_675_900, 705);
  const llvmObservations = new Map([[path, firstLlvm]]);
  assert.deepEqual(movedRows({ base: cBase, identities: ids, observations: new Map([[path, firstC]]), band: 1 }), []);
  assert.deepEqual(movedRows({ base: llvmBase, identities: ids, observations: llvmObservations, band: 1 }), [path]);
  const llvm = compareCounts({ backend: "llvm", base: llvmBase, revision: NOW, identities: ids,
    observations: llvmObservations, repeats: llvmObservations, band: 1 });
  assert.equal(llvm.dropped[0]?.path, path);

  const wrongRepeat = { [path]: counted(100_802_960, 704) };
  const c = compare(cBase, { [path]: firstC }, ids, wrongRepeat);
  assert.deepEqual(c.held, [{ path, text: "repeat counted 704 repetitions; base requires 703" }]);
  assert.equal(verdictOf([c, llvm]), "held");
  assert.equal(verdictOf([compare(cBase, { [path]: firstC }), llvm]), "pass");

  const lost = compare(cBase, { [path]: { kind: "absent", reason: "refused" } }, ids, wrongRepeat);
  assert.equal(verdictOf([lost, llvm]), "fail");
  assert.match(lost.lost[0]!.text, /refused\. repeat counted 704 repetitions; base requires 703/);
});

test("a rise inside the band passes and keeps the base's row, measured commit and all", () => {
  const result = compare(base({ [fib]: { instructions: 10_000_000, reps: 10, commit: OLDER } }), { [fib]: counted(10_000_900) });
  assert.equal(verdictOf([result]), "pass");
  assert.equal(result.kept, 1);
  assert.deepEqual(result.snapshot.rows, base({ [fib]: { instructions: 10_000_000, reps: 10, commit: OLDER } }).rows);
  assert.equal(result.snapshot.metadata.revision, NOW);
});

test("a drop past the band passes and is rewritten at the measured commit", () => {
  const result = compare(base({ [fib]: { instructions: 10_000_000, reps: 10 } }), { [fib]: counted(9_000_000) });
  assert.equal(verdictOf([result]), "pass");
  assert.equal(result.dropped.length, 1);
  assert.deepEqual(result.snapshot.rows, [{ path: fib, value: { source: SOURCE, driver: DRIVER, commit: NOW, instructions: 9_000_000, reps: 10 } }]);
});

test("a row the base has no count for is pending, written, and never red", () => {
  const result = compare(base({}), { [fib]: counted(5_000) });
  assert.equal(verdictOf([result]), "pass");
  assert.deepEqual(result.pending.map(one => one.path), [fib]);
  assert.equal(result.snapshot.rows[0]!.value.commit, NOW);
});

test("a changed source identity and a changed driver identity each invalidate the row: recorded fresh, never compared", () => {
  for (const changed of [{ source: OTHER }, { driver: OTHER }]) {
    // A rise of 100% that would be red if it were compared.
    const result = compare(base({ [fib]: { instructions: 10_000, reps: 10, ...changed } }), { [fib]: counted(20_000) });
    assert.equal(verdictOf([result]), "pass", JSON.stringify(changed));
    assert.equal(result.invalidated.length, 1);
    assert.match(result.invalidated[0]!.text, new RegExp(`^${Object.keys(changed)[0]} identity changed`));
    assert.equal(result.snapshot.rows[0]!.value.instructions, 20_000);
  }
});

test("a comparable count lost by the row's own run is red; one the instrument could not take holds", () => {
  const was = base({ [fib]: { instructions: 10_000, reps: 10 }, [loop]: { instructions: 10_000, reps: 10 } });
  assert.equal(verdictOf([compare(was, { [fib]: { kind: "absent", reason: "refused" }, [loop]: counted(10_000) })]), "fail");
  assert.equal(verdictOf([compare(was, { [fib]: { kind: "failed", stage: "row", reason: "clang: error" }, [loop]: counted(10_000) })]), "fail");
  const held = compare(was, { [fib]: { kind: "failed", stage: "instrument", reason: "count driver" }, [loop]: counted(10_000) });
  assert.equal(verdictOf([held]), "held");
  assert.match(held.held[0]!.text, /the count instrument failed: count driver/);
  // An incomplete run, where a row named no result at all, holds too.
  const incomplete = compareCounts({ backend: "c", base: was, revision: NOW, identities: identities(fib, loop), observations: new Map([[loop, counted(10_000)]]), band: 1 });
  assert.equal(verdictOf([incomplete]), "held");
  assert.deepEqual(incomplete.held.map(one => one.path), [fib]);
  // Red over held, over green.
  assert.equal(verdictOf([held, compare(was, { [fib]: counted(30_000), [loop]: counted(10_000) })]), "fail");
});

test("rows with nothing to count are listed, not recorded, and a case that is gone leaves the snapshot", () => {
  const result = compare(base({ [loop]: { instructions: 10_000, reps: 10 } }), { [fib]: { kind: "launch" } });
  assert.deepEqual(result.unmeasured.map(one => one.path), [fib]);
  assert.deepEqual(result.gone.map(one => one.path), [loop]);
  assert.deepEqual(result.snapshot.rows, []);
  assert.equal(verdictOf([result]), "pass");
});

test("seeding with no base records every count it takes and holds nothing", () => {
  const result = compare(null, { [fib]: counted(5_000), [loop]: { kind: "missing", reason: "no line" } });
  assert.equal(verdictOf([result]), "pass");
  assert.deepEqual(result.pending.map(one => one.path), [fib]);
  assert.deepEqual(result.unmeasured.map(one => one.path), [loop]);
});

test("counts compare as integers: a few instructions per op keep their resolution, and differing repetitions compare per op", () => {
  assert.equal(changeBasisPoints({ instructions: 100_000_000, reps: 10_000_000 }, { instructions: 100_009_000, reps: 10_000_000 }).exceeds(1), 0);
  assert.equal(changeBasisPoints({ instructions: 100_000_000, reps: 10_000_000 }, { instructions: 100_011_000, reps: 10_000_000 }).exceeds(1), 1);
  assert.equal(changeBasisPoints({ instructions: 100_000_000, reps: 10 }, { instructions: 200_000_000, reps: 20 }).exceeds(1), 0);
  assert.equal(changeBasisPoints({ instructions: 100_000_000, reps: 10 }, { instructions: 98_000_000, reps: 10 }).exceeds(1), -1);
  assert.equal(perOp({ instructions: 101_699_726, reps: 16 }), 6_356_233);
});

test("the record reads back what it wrote, refuses another backend's or revision's rows, and is written whole", t => {
  const store = testScratch(t, "native-counts-store");
  const verdict: CountVerdict = { version: 1, revision: BASE, base: null, verdict: "pass", backends: [], walls: { [fib]: 12 } };
  const c = base({ [fib]: { instructions: 10_000, reps: 10 } }), llvm = base({ [fib]: { instructions: 11_000, reps: 10 } }, "llvm");
  const written = writeSnapshots(store, [c, llvm], verdict);
  assert.equal(written, join(store, BASE));
  const read = readSnapshots(written);
  assert.equal(read.revision, BASE);
  assert.deepEqual(read.snapshots.get("c"), c);
  assert.deepEqual(read.verdict, verdict);
  assert.equal(parseCountSnapshot(readFileSync(join(written, "llvm.tsv"), "utf8")).rows[0]!.value.instructions, 11_000);
  // Written again at the same revision, it is replaced whole.
  writeSnapshots(store, [base({ [fib]: { instructions: 9_000, reps: 10 } }), llvm], verdict);
  assert.equal(readSnapshots(written).snapshots.get("c")!.rows[0]!.value.instructions, 9_000);
  assert.deepEqual(storedRevisions(store), [BASE]);
  // A snapshot under another revision's name is refused: a stale-commit base.
  const stale = join(store, NOW); mkdirSync(stale);
  for (const backend of ["c", "llvm"]) writeFileSync(join(stale, `${backend}.tsv`), readFileSync(join(written, `${backend}.tsv`)));
  assert.throws(() => readSnapshots(stale), /was accepted at aaaaaaaaaaaa, not bbbbbbbbbbbb/);
  // One backend's file holding the other's rows is refused.
  writeFileSync(join(stale, "c.tsv"), serializeCountSnapshot({ ...llvm, metadata: { ...llvm.metadata, revision: NOW } }));
  assert.throws(() => readSnapshots(stale), /holds llvm's rows/);
  // A missing backend is refused.
  const partial = join(store, OLDER); mkdirSync(partial);
  writeFileSync(join(partial, "c.tsv"), serializeCountSnapshot({ ...c, metadata: { ...c.metadata, revision: OLDER } }));
  assert.throws(() => readSnapshots(partial), /llvm\.tsv is missing/);
  // A malformed row is refused.
  assert.throws(() => parseCountSnapshot(`# nts-native-counts {"version":1,"backend":"c","revision":"${BASE}"}\n${fib}\t{"source":"${SOURCE}","driver":"${DRIVER}","commit":"${BASE}","instructions":0,"reps":1}\n`), /instructions is not a positive/);
  assert.throws(() => writeSnapshots(store, [c], verdict), /names every backend once/);
  // Pruning keeps what it is told, and clears a stopped writer's partial directory.
  mkdirSync(join(store, `.${BASE}.left-over`));
  assert.deepEqual(pruneSnapshots(store, new Set([BASE])).sort(), [`.${BASE}.left-over`, NOW, OLDER].sort());
  assert.deepEqual(storedRevisions(store), [BASE]);
  assert.ok(existsSync(join(store, BASE, "verdict.json")));
});

test("a move past the band decides only when its repeat reproduces it", () => {
  const was = base({ [fib]: { instructions: 10_000_000, reps: 10 }, [loop]: { instructions: 10_000, reps: 10 } });
  const first = { [fib]: counted(10_100_000), [loop]: counted(10_000) };
  assert.deepEqual(movedRows({ base: was, identities: identities(fib, loop), observations: new Map(Object.entries(first)), band: 1 }), [fib]);
  // Its repeat agrees: red, and the line says so.
  const confirmed = compare(was, first, undefined, { [fib]: counted(10_100_400) });
  assert.equal(verdictOf([confirmed]), "fail");
  assert.match(confirmed.rose[0]!.text, /its repeat agrees \(1010040 per op\)/);
  // Its repeat disagrees past the band: unsteady, never red, and the base row stays.
  const unsteady = compare(was, first, undefined, { [fib]: counted(9_500_000) });
  assert.equal(verdictOf([unsteady]), "pass");
  assert.equal(unsteady.unsteady.length, 1);
  assert.match(unsteady.unsteady[0]!.text, /but its repeat counted 950000 per op .*the base row stays/);
  assert.deepEqual(unsteady.snapshot.rows.find(row => row.path === fib)!.value.instructions, 10_000_000);
  // A drop past the band that does not reproduce is not written either.
  const drop = compare(was, { ...first, [fib]: counted(9_000_000) }, undefined, { [fib]: counted(10_000_000) });
  assert.equal(drop.dropped.length, 0);
  assert.equal(drop.unsteady.length, 1);
  // A moved row whose repeat was not taken, or failed, holds.
  assert.equal(verdictOf([compare(was, first, undefined, {})]), "held");
  assert.match(compare(was, first, undefined, { [fib]: { kind: "failed", stage: "instrument", reason: "driver" } }).held[0]!.text, /its repeat failed: driver/);
});

test("a row unsteady on three consecutive accepted revisions is red by name", () => {
  const was = base({ [fib]: { instructions: 10_000_000, reps: 10 } });
  const observations = new Map([[fib, counted(10_100_000)]]), repeats = new Map([[fib, counted(9_500_000)]]);
  let streaks: Record<string, number> = {};
  for (let revision = 1; revision < UNSTEADY_LIMIT; revision++) {
    const result = compareCounts({ backend: "c", base: was, revision: NOW, identities: identities(fib), observations, repeats, streaks, band: 1 });
    assert.equal(verdictOf([result]), "pass", `revision ${revision}`);
    assert.match(result.unsteady[0]!.text, new RegExp(`unsteady for ${revision} accepted revision`));
    streaks = result.streaks;
  }
  const third = compareCounts({ backend: "c", base: was, revision: NOW, identities: identities(fib), observations, repeats, streaks, band: 1 });
  assert.equal(verdictOf([third]), "fail");
  assert.match(third.stuck[0]!.text, /^unsteady for 3 mains: 1000000 -> 1010000 per op .*repeat counted 950000/);
  // A steady revision between them starts the count again.
  const steady = compareCounts({ backend: "c", base: was, revision: NOW, identities: identities(fib), observations: new Map([[fib, counted(10_000_000)]]), streaks, band: 1 });
  assert.deepEqual(steady.streaks, {});
});

test("an agreeing repeat decides nothing for a declared row, and still decides an undeclared one", () => {
  // symbol-keyed-map's own C counts (docs/records/native-counts-proof-1083.md):
  // base at one mode, and a first count and repeat that agree at another.
  const was = base({ [fib]: { instructions: 472069, reps: 1 }, [loop]: { instructions: 472069, reps: 1 } });
  const observations = new Map([[fib, counted(512047, 1)], [loop, counted(512047, 1)]]);
  const repeats = new Map([[fib, counted(512042, 1)], [loop, counted(512042, 1)]]);
  const known = new Map([[fib, { issue: 1178, why: "address-keyed hashing" }]]);
  const run = (streaks: Record<string, number>, declared: ReadonlyMap<string, { issue: number; why: string }> = known) =>
    compareCounts({ backend: "c", base: was, revision: NOW, identities: identities(fib, loop), observations, repeats, streaks, known: declared, band: 1 });
  // Control: undeclared, the agreeing pair is a rise.
  assert.deepEqual(run({}, new Map()).rose.map(line => line.path).sort(), [fib, loop].sort());
  // Declared with its issue: unsteady on every run, never red by streak; the undeclared row beside it still rises.
  const declared = run({ [fib]: UNSTEADY_LIMIT + 4, [loop]: 1 });
  assert.deepEqual([declared.rose.map(line => line.path), declared.stuck.length, declared.unsteady.map(line => line.path)], [[loop], 0, [fib]]);
  assert.match(declared.unsteady[0]!.text, /its repeat agrees \(512042 per op\), but the row is known unsteady \(#1178: address-keyed hashing\)/);
  assert.equal(declared.snapshot.rows.find(row => row.path === fib)!.value.instructions, 472069);
  // An agreeing drop of a declared row moves no base either.
  const dropped = compareCounts({ backend: "c", base: base({ [fib]: { instructions: 512047, reps: 1 } }), revision: NOW, identities: identities(fib),
    observations: new Map([[fib, counted(472069, 1)]]), repeats: new Map([[fib, counted(472066, 1)]]), known, band: 1 });
  assert.deepEqual([dropped.dropped.length, dropped.unsteady.length, dropped.snapshot.rows[0]!.value.instructions], [0, 1, 512047]);
  // Inside its band, a declared row is kept like any other, and its streak ends.
  const steady = compareCounts({ backend: "c", base: was, revision: NOW, identities: identities(fib), observations: new Map([[fib, counted(472069, 1)]]),
    streaks: { [fib]: 2 }, known, band: 1 });
  assert.deepEqual([steady.kept, steady.streaks], [1, {}]);
});

test("one stray disagreement never stops a real change from moving an undeclared row's base", () => {
  // Accept each passing revision's snapshot and streaks as the full check
  // does, and count the same row through a disagreement and then a real move.
  const sequence = (moves: [number, number][]) => {
    let snapshot = base({ [fib]: { instructions: 10_000_000, reps: 10 } }), streaks: Record<string, number> = {};
    return moves.map(([first, repeat]) => {
      const result = compareCounts({ backend: "c", base: snapshot, revision: NOW, identities: identities(fib),
        observations: new Map([[fib, counted(first)]]), repeats: new Map([[fib, counted(repeat)]]), streaks, band: 1 });
      const verdict = verdictOf([result]);
      if (verdict === "pass") { snapshot = result.snapshot; streaks = result.streaks; }
      return [verdict, result.dropped.length ? "dropped" : result.unsteady.length ? "unsteady" : result.stuck.length ? "stuck" : "kept",
        snapshot.rows[0]!.value.instructions, streaks[fib] ?? 0];
    });
  };
  // b: one transient disagreement; c: a real 10% improvement; d-f: the improved code.
  const improved: [number, number][] = [[10_500_000, 10_000_000], [9_000_000, 9_000_000], [9_000_000, 9_000_000], [9_000_000, 9_000_000], [9_000_000, 9_000_000]];
  assert.deepEqual(sequence(improved), [["pass", "unsteady", 10_000_000, 1], ["pass", "dropped", 9_000_000, 0],
    ["pass", "kept", 9_000_000, 0], ["pass", "kept", 9_000_000, 0], ["pass", "kept", 9_000_000, 0]]);
  // Control: the same sequence without the disagreement.
  assert.deepEqual(sequence(improved.slice(1)), [["pass", "dropped", 9_000_000, 0], ["pass", "kept", 9_000_000, 0], ["pass", "kept", 9_000_000, 0], ["pass", "kept", 9_000_000, 0]]);
  // A real rise after a disagreement is red at its own revision, as a rise.
  const rose = compareCounts({ backend: "c", base: base({ [fib]: { instructions: 10_000_000, reps: 10 } }), revision: NOW, identities: identities(fib),
    observations: new Map([[fib, counted(11_000_000)]]), repeats: new Map([[fib, counted(11_000_000)]]), streaks: { [fib]: 1 }, band: 1 });
  assert.deepEqual([verdictOf([rose]), rose.rose.length, rose.stuck.length], ["fail", 1, 0]);
});
