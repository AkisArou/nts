// The rank slices' kernel properties have exactly one writer (rank-slices.ts,
// called only by the landing service, which runs main's code). A worker tree's
// admission only reads the kernel and the line: a tree from before a change
// that wrote other properties would otherwise keep writing them until it
// rebased (on 2026-11-28 a worker tree's MemoryHigh cap stalled the machine).
// The test-host audit applies this rule to every tooling source.

/** The one module that writes the slices, and the one that calls it. */
export const RANK_SLICE_WRITER = "tooling/gate/rank-slices.ts";
export const RANK_SLICE_CALLER = "tooling/landing/service.ts";

const RULE = "tooling/gate/rank-slice-writers.ts";
const test = (file: string) => /\.test\.[cm]?[jt]s$|-fixture\.[cm]?[jt]s$/.test(file);
const slices = /\bRANK_SLICES?\b|nts-r(?:landings|culprits|agentjob|backgrnd)\.slice|\bnts\.slice\b/;

/** What in `source` (at `file`, relative to the root) reaches a rank slice's properties outside their writer. */
export function rankSliceWriterProblems(file: string, source: string): string[] {
  if (test(file) || file === RANK_SLICE_WRITER || file === RULE) return [];
  const problems: string[] = [];
  if (file !== RANK_SLICE_CALLER && /\bensureRankSlices\b/.test(source))
    problems.push(`${file}: only ${RANK_SLICE_CALLER} sets the rank slices' properties (ensureRankSlices)`);
  if (/set-property/.test(source) && slices.test(source))
    problems.push(`${file}: names a rank slice beside set-property; only ${RANK_SLICE_WRITER} writes a rank slice's properties`);
  return problems;
}
