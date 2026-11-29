/** The profile ceiling and the observed set it accepts. */
export type ProfileBaseline = { commit: string; ceiling: number; pairs: ProfilePair[] };
export type ProfilePair = [site: string, cause: string];

const BASELINE_HEADER = "# nts-profile-pairs\t1\t";
const FAILURE_PREFIX = "profile refusal ceiling: ";

export function profilePair(value: unknown): value is ProfilePair {
  if (!Array.isArray(value) || value.length !== 2 || typeof value[0] !== "string" ||
      typeof value[1] !== "string" || !value[1]) return false;
  const site = /^([^\r\n\t]+):\d+:\d+$/.exec(value[0]);
  return site !== null && site[1]!.split("/").every(part => part !== "" && part !== "." && part !== "..");
}

export function profilePairKey(pair: ProfilePair): string {
  return JSON.stringify(pair);
}

function canonicalPairs(pairs: readonly ProfilePair[]): boolean {
  const keys = pairs.map(profilePairKey);
  return keys.every((key, index) => index === 0 || keys[index - 1]! < key);
}

function natural(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
}

function decimal(value: string | undefined): number {
  return /^(0|[1-9]\d*)$/.test(value ?? "") ? Number(value) : NaN;
}

export function formatProfileBaseline({ commit, ceiling, pairs }: ProfileBaseline): string {
  if (!/^[0-9a-f]{40}$/.test(commit) || !natural(ceiling) || pairs.length > ceiling ||
      !pairs.every(profilePair) || !canonicalPairs(pairs))
    throw Error("profile baseline needs a source commit, canonical pairs, and a ceiling at least as large as its pair count");
  const header = `${BASELINE_HEADER}${commit}\t${ceiling}\t${pairs.length}`;
  return [header, ...pairs.map(([site, cause]) => `${site}\t${JSON.stringify(cause)}`), ""].join("\n");
}

export function readProfileBaseline(text: string): ProfileBaseline {
  const [header, ...lines] = text.split("\n");
  if (!header?.startsWith(BASELINE_HEADER) || lines.pop() !== "")
    throw Error("incomplete or unrecognized profile baseline");
  const [commit, limit, count] = header.slice(BASELINE_HEADER.length).split("\t");
  if (decimal(count) !== lines.length) throw Error("profile baseline pair count does not match its header");
  const pairs = lines.map(line => {
    const tab = line.indexOf("\t");
    if (tab < 0) throw Error("profile baseline row has no cause");
    const pair: unknown = [line.slice(0, tab), JSON.parse(line.slice(tab + 1))];
    if (!profilePair(pair)) throw Error("invalid profile baseline pair");
    return pair;
  });
  const baseline = { commit: commit ?? "", ceiling: decimal(limit), pairs };
  if (formatProfileBaseline(baseline) !== text) throw Error("profile baseline is not canonical");
  return baseline;
}

export function refusalCeilingReport(baseline: ProfileBaseline, pairs: readonly ProfilePair[]): string {
  const accepted = new Set(baseline.pairs.map(profilePairKey));
  const introduced = pairs.filter(pair => !accepted.has(profilePairKey(pair)));
  return FAILURE_PREFIX + JSON.stringify({
    ceiling: baseline.ceiling, total: pairs.length, matched: pairs.length - introduced.length, introduced,
  });
}

function introducedRows(report: string, expected: { total: number; ceiling: number }): string[] | undefined {
  try {
    const { ceiling, total, matched, introduced } = JSON.parse(report) as Record<string, unknown>;
    if (!natural(ceiling) || !natural(total) || !natural(matched) || total <= ceiling || matched > ceiling ||
        total !== expected.total || ceiling !== expected.ceiling ||
        !Array.isArray(introduced) || !introduced.every(profilePair)) return;
    const rows = [...new Set(introduced.map(profilePairKey))].sort();
    return rows.length === total - matched ? rows : undefined;
  } catch {
    return;
  }
}

/** The complete set of introduced pairs reported by the ceiling failure branch. */
export function refusalCeilingIdentity(lines: readonly string[], expected: { total: number; ceiling: number }): string[] | undefined {
  let identity: string[] | undefined;
  for (const line of lines) {
    if (!line.startsWith(FAILURE_PREFIX)) continue;
    const rows = introducedRows(line.slice(FAILURE_PREFIX.length), expected);
    if (!rows || (identity && JSON.stringify(identity) !== JSON.stringify(rows))) return;
    identity = rows;
  }
  return identity;
}
