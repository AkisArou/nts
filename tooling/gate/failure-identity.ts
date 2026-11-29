// One complete report per failed step. Rows are kind followed by stable subjects.
export type FailureRow = readonly [kind: string, ...subjects: string[]];
const PREFIX = "nts failure identity ";

export function failureIdentityFrame(step: string, rows: readonly FailureRow[]): string {
  return PREFIX + JSON.stringify({version: 1, step, count: rows.length, rows}) + "\n";
}

function isFailureRow(row: unknown): row is FailureRow {
  return Array.isArray(row) && row.length > 0 && row.every(part => typeof part === "string" && part.length > 0);
}

export function framedFailureIdentity(step: string, log: string): string[] | undefined {
  const lines = log.split("\n");
  const incomplete = lines.pop()!;
  const frames = lines.filter(line => line.startsWith(PREFIX));
  if (frames.length !== 1 || incomplete.startsWith(PREFIX)) return;
  try {
    const frame = JSON.parse(frames[0]!.slice(PREFIX.length)) as {
      version?: unknown; step?: unknown; count?: unknown; rows?: unknown;
    } | null;
    if (frame?.version !== 1 || frame.step !== step || !Array.isArray(frame.rows) ||
        !frame.rows.length || frame.rows.length !== frame.count || !frame.rows.every(isFailureRow)) return;
    return [...new Set(frame.rows.map(row => JSON.stringify(row)))].sort();
  } catch {
    return;
  }
}
