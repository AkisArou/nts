// Which files are test code: the test files and the shared fixture modules
// under tooling/. The timing lint walks exactly these (test-timing.ts), and
// owed.mjs owes the lint's test for exactly these paths. A leaf with no
// imports, so the selector reaching it reaches nothing else.

/** The tree the timing lint reads. */
export const LINTED_TREE = "tooling";
/** A test file (`*.test.ts`, `*.test.mjs`) or a shared fixture module (`*-fixture.ts`, `*-fixture.mjs`), by its name. */
export const isTestCode = (name: string): boolean => /\.test\.(?:ts|mjs)$|-fixture\.(?:ts|mjs)$/.test(name);
/** Whether the timing lint reads `path` (repository-relative). */
export const lintsPath = (path: string): boolean => path.startsWith(LINTED_TREE + "/") && isTestCode(path.slice(path.lastIndexOf("/") + 1));
