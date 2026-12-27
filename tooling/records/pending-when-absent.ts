// Record files whose absence the records check lists as pending: one file per
// case, written by the full check after landing. Deleting one is how a change
// re-requests its case, so the inverse of that deletion is absence, never the
// old bytes: a full-check culprit revert leaves such a file absent
// (full-check/git.ts `revertTree`). Ratchets (outcomes) and whole-file tables
// are not listed: their old bytes are the conservative inverse.
import { RECORDS, recordPath } from "../differential/oracle-record-paths.ts";
import { CENSUS_PROGRAM, CENSUS_STORE } from "./memory-census-paths.ts";

/** The directories that hold such files, repository-relative. */
export const PENDING_WHEN_ABSENT_DIRECTORIES: readonly string[] = [RECORDS, CENSUS_STORE];

/** Whether `path` is one case's record whose absence means pending. */
export function pendingWhenAbsent(path: string): boolean {
  if (path.startsWith(`${CENSUS_STORE}/`) && path.endsWith(".json"))
    return CENSUS_PROGRAM.test(path.slice(CENSUS_STORE.length + 1, -".json".length));
  if (!path.startsWith(`${RECORDS}/`) || !path.endsWith(".json")) return false;
  try { return recordPath(path.slice(RECORDS.length + 1, -".json".length)) === path; } catch { return false; }
}
