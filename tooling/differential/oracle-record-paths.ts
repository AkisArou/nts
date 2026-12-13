// Pure record names: transport and identity readers need no corpus inventory.
import {posix} from 'node:path';

export const RECORDS = 'results/oracle-counts';
export const GENERATOR = `${RECORDS}/_generator.json`;

export function recordPath(fixture:string):string {
  if (!/^(?:tests\/programs|benchmarks\/cases)\/[^/]+$/.test(fixture)
    || /[\x00-\x1f\x7f\\]/.test(fixture) || posix.normalize(fixture) !== fixture) {
    throw new Error(`oracle records: invalid fixture ${JSON.stringify(fixture)}`);
  }
  return `${RECORDS}/${fixture}.json`;
}

export const SCOPED_RECORD = "Full-check-record: ";

/** The full check's scoped inverse carries its culprit and selected shards. */
export function scopedProgramRecordRevert(message: string): {culprit: string; paths: string[]} | undefined {
  const culprit = /^This reverts commit ([0-9a-f]{40,64})\.$/m.exec(message)?.[1];
  const paths = message.split("\n").filter(line => line.startsWith(SCOPED_RECORD)).map(line => line.slice(SCOPED_RECORD.length));
  if (!culprit || !paths.length || !paths.every(path => {
    if (!path.startsWith(`${RECORDS}/tests/programs/`) || !path.endsWith(".json")) return false;
    try { return recordPath(path.slice(RECORDS.length + 1, -".json".length)) === path; }
    catch { return false; }
  })) return;
  return {culprit, paths: [...new Set(paths)].sort()};
}
