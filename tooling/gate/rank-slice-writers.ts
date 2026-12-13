// The rank slices' kernel properties have exactly one writer (rank-slices.ts,
// called only by the landing service, which runs main's code). A worker tree's
// admission only reads the kernel and the line: a tree from before a change
// that wrote other properties would otherwise keep writing them until it
// rebased (on 2026-11-28 a worker tree's MemoryHigh cap stalled the machine).
// The test-host audit applies this rule to every tooling source.
//
// The writer itself only ever releases the runtime control layer, to a
// literal zero: before 2026-12-03 admission raised the landing's protection
// there (`set-property --runtime <slice> MemoryLow=<p90>`), and that tooling
// still runs whenever a historical commit's tools do. On 2026-12-13 a
// historical benchmark count raised it with no landing running.

/** The one module that writes the slices, and the one that calls it. */
export const RANK_SLICE_WRITER = "tooling/gate/rank-slices.ts";
export const RANK_SLICE_CALLER = "tooling/landing/service.ts";

const RULE = "tooling/gate/rank-slice-writers.ts";
const RULE_TEST = "tooling/gate/rank-slice-writers.test.ts";
const slices = /\bRANK_SLICES?\b|nts-r(?:landings|culprits|agentjob|backgrnd)\.slice|\bnts\.slice\b/;
const runtimeFlag = /["'`]--runtime["'`]/g;
const runtimeRelease = /\[\s*["'`]set-property["'`]\s*,\s*["'`]--runtime["'`]\s*,\s*[\w.]+\s*,\s*["'`]MemoryLow=0["'`]\s*\]/g;

/** What in `source` (at `file`, relative to the root) reaches a rank slice's properties outside their writer. */
export function rankSliceWriterProblems(file: string, source: string): string[] {
  if (file === RULE || file === RULE_TEST) return [];
  if (file === RANK_SLICE_WRITER) {
    const flags = source.match(runtimeFlag)?.length ?? 0, releases = source.match(runtimeRelease)?.length ?? 0;
    return flags > releases
      ? [`${file}: writes the runtime control layer other than as ["set-property", "--runtime", <unit>, "MemoryLow=0"]; only a release may write it`]
      : [];
  }
  const problems: string[] = [];
  const writer = (file === RANK_SLICE_CALLER ? /\bkeepRankSlices\b/ : /\b(?:ensureRankSlices|keepRankSlices)\b/).exec(source)?.[0];
  if (writer)
    problems.push(`${file}: only ${RANK_SLICE_CALLER} sets the rank slices' properties (${writer})`);
  if (/set-property/.test(source) && (slices.test(source) || /\bMemoryLow\b/.test(source)))
    problems.push(`${file}: names a rank slice or MemoryLow beside set-property; only ${RANK_SLICE_WRITER} writes a rank slice's properties`);
  // The bus has two setters: the manager's, which names the unit, and the
  // unit object's own (org.freedesktop.systemd1.Unit, at the unit's path).
  const bus = /\b(SetUnitProperties|SetProperties)\b/.exec(source)?.[1];
  if (bus)
    problems.push(`${file}: calls ${bus === "SetUnitProperties" ? "the manager's SetUnitProperties" : "a unit's SetProperties"}, the bus form of set-property; only ${RANK_SLICE_WRITER} writes a rank slice's properties`);
  return problems;
}
