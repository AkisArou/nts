export const BLOCKERS_RAW_LOG = "blockers-fixtures.log";

const expected = new Set(["reproduces", "guard ok"]);
const failed = new Set(["CHANGED", "REGRESSED"]);
const unmeasured = new Set(["NO OUTPUT", "NOT ITS OWN", "NOTHING EMITTED", "DID NOT LINK", "DID NOT LOAD", "PROBE FAILED", "CONTROL FAILED"]);
const namePattern = /^[^\s/:]+$/;
const outcomes = [...expected, "FIXED", ...failed, ...unmeasured].join("|");
const fixtureRow = new RegExp(String.raw`^  (${outcomes}) +([^\s/:]+)(:|\r?$)`, "gm");
type FixtureRow = [name: string, outcome: string];

function fixtureRows(log: string) {
  const total = /^  (\d+) fixture\(s\), (\d+) as expected, (\d+) needing a person/m.exec(log);
  if (!total) return undefined;
  const rows = new Map<string, string>();
  let unexpected = 0;
  for (const [, outcome, name, suffix] of log.matchAll(fixtureRow)) {
    const asExpected = expected.has(outcome!);
    if (asExpected === (suffix === ":")) continue;
    if (rows.has(name!)) return undefined;
    rows.set(name!, outcome!);
    if (!asExpected) unexpected++;
  }
  return unexpected === Number(total[3]) ? { rows, count: Number(total[1]), expected: Number(total[2]), unexpected } : undefined;
}

/** Failure identity in historical sidecars may be complete even without positive rows. */
export function blockerFailures(log: string): { failed: string[]; unmeasured: string[] } | undefined {
  const parsed = fixtureRows(log);
  if (!parsed) return undefined;
  const names = (outcomes: ReadonlySet<string>) => [...parsed.rows].filter(([, outcome]) => outcomes.has(outcome)).map(([name]) => name).sort();
  return { failed: names(failed), unmeasured: names(unmeasured) };
}

/** A portable PASS needs complete fixture rows, including explicit positive identities. */
export function blockerFixtureEvidence(log: string): FixtureRow[] | undefined {
  const parsed = fixtureRows(log);
  if (!parsed || parsed.rows.size !== parsed.count || parsed.expected + parsed.unexpected !== parsed.count) return undefined;
  const rows = [...parsed.rows];
  return validBlockerFixtureEvidence(rows) ? rows : undefined;
}

export function validBlockerFixtureEvidence(value: unknown): value is FixtureRow[] {
  return Array.isArray(value) && value.every(row => Array.isArray(row) && row.length === 2 &&
    typeof row[0] === "string" && namePattern.test(row[0]) &&
    (expected.has(row[1]) || row[1] === "FIXED" || unmeasured.has(row[1]))) &&
    new Set(value.map(([name]) => name)).size === value.length;
}

export function coversBlockerFixtures(value: unknown, names: readonly string[]): value is FixtureRow[] {
  if (!validBlockerFixtureEvidence(value)) return false;
  const measured = new Set(value.filter(([, outcome]) => !unmeasured.has(outcome)).map(([name]) => name));
  return names.every(name => measured.has(name));
}

/** Restore the fixture identities in the format the probe's sidecar reader consumes. */
export function blockerFixtureLog(rows: readonly FixtureRow[]): string {
  const passing = rows.filter(([, outcome]) => expected.has(outcome)).length;
  return [...rows.map(([name, outcome]) => `  ${outcome}  ${name}${expected.has(outcome) ? "" : ":"}`),
    `  ${rows.length} fixture(s), ${passing} as expected, ${rows.length - passing} needing a person\n`].join("\n");
}
