// One report per failed step. Rows are kind followed by stable subjects.
export type FailureRow = readonly [kind: string, ...subjects: string[]];
type UnmeasuredKind = "path";
const PREFIX = "nts failure identity ";

export function failureIdentityFrame(step: string, rows: readonly FailureRow[], unmeasuredKinds: readonly UnmeasuredKind[] = []): string {
  return PREFIX + JSON.stringify({version: 1, step, count: rows.length, rows,
    ...(unmeasuredKinds.length ? {unmeasuredKinds} : {})}) + "\n";
}

function isFailureRow(row: unknown): row is FailureRow {
  return Array.isArray(row) && row.length > 0 && row.every(part => typeof part === "string" && part.length > 0);
}

export function framedFailureEvidence(step: string, log: string): {rows: string[]; unmeasuredKinds: UnmeasuredKind[]} | undefined {
  const lines = log.split("\n");
  const incomplete = lines.pop()!;
  const frames = lines.filter(line => line.startsWith(PREFIX));
  if (frames.length !== 1 || incomplete.startsWith(PREFIX)) return;
  let frame: {version?: unknown; step?: unknown; count?: unknown; rows?: unknown; unmeasuredKinds?: unknown} | null;
  try { frame = JSON.parse(frames[0]!.slice(PREFIX.length)); }
  catch { return; }
  if (frame?.version !== 1 || frame.step !== step || !Array.isArray(frame.rows) ||
      !frame.rows.length || frame.rows.length !== frame.count || !frame.rows.every(isFailureRow)) return;
  const kinds = frame.unmeasuredKinds === undefined ? [] : frame.unmeasuredKinds;
  if (!Array.isArray(kinds)) throw Error(`${step} failure identity: unmeasuredKinds must be an array`);
  const unmeasured = new Set<UnmeasuredKind>();
  for (const kind of kinds) {
    if (step !== "rust-inputs" || kind !== "path")
      throw Error(`${step} failure identity: unknown unmeasured kind ${JSON.stringify(kind)}`);
    if (frame.rows.some(([rowKind]) => rowKind === kind))
      throw Error(`${step} failure identity: rows reported for unmeasured kind ${kind}`);
    unmeasured.add(kind);
  }
  return {rows: [...new Set(frame.rows.map(row => JSON.stringify(row)))].sort(), unmeasuredKinds: [...unmeasured]};
}

export function framedFailureIdentity(step: string, log: string): string[] | undefined {
  return framedFailureEvidence(step, log)?.rows;
}
