// check.ts's command line, parsed once: its subcommand, its positionals, its
// flags and its valued options. A valued option takes the next token as its
// value whatever that token looks like (or `--name=value`), so a value such as
// `--what --dry-run` is never read as a mode. Every dispatch reads this
// parse; none searches the raw arguments (on 2026-12-13 a job label of
// `--dry-run` would have turned a release wake into a worker proof).

/** The options that take a value. */
export const VALUED_OPTIONS: ReadonlySet<string> = new Set(["--branch", "--note", "--costs", "--step", "--pid", "--what"]);

/**
 * What each subcommand takes besides its positionals. Any other flag or
 * option is refused before the subcommand acts: `withdraw <id> --dry-run`
 * must not withdraw, nor `retry <id> --owed-tests` requeue, as if the mode
 * were not there.
 */
export const SUBCOMMAND_GRAMMAR: Readonly<Record<string, { flags: readonly string[]; options: readonly string[] }>> = {
  status: { flags: ["--json"], options: [] },
  serve: { flags: [], options: [] },
  withdraw: { flags: [], options: [] },
  retry: { flags: [], options: [] },
  rerun: { flags: ["--trace-rust-inputs"], options: ["--step"] },
  "wake-release": { flags: [], options: ["--pid", "--what"] },
};

/** The subcommands; any other first positional is a commit to land or prove. */
export const SUBCOMMANDS: ReadonlySet<string> = new Set(Object.keys(SUBCOMMAND_GRAMMAR));

export type CheckArguments = {
  /** The first positional when it names a subcommand, else null (a commit, or nothing). */
  subcommand: string | null;
  /** The positionals in order, the subcommand included. */
  positionals: readonly string[];
  /** The flags given, by name. */
  flags: ReadonlySet<string>;
  /** The valued options given, by name; a repeated one keeps its last value. */
  options: ReadonlyMap<string, string>;
  /** Valued options given with no value after them. */
  missing: readonly string[];
};

export function parseCheckArguments(argv: readonly string[]): CheckArguments {
  const positionals: string[] = [], flags = new Set<string>(), options = new Map<string, string>(), missing: string[] = [];
  for (let at = 0; at < argv.length; at++) {
    const token = argv[at]!;
    if (token === "--") { positionals.push(...argv.slice(at + 1)); break; }
    if (!token.startsWith("--")) { positionals.push(token); continue; }
    const equals = token.indexOf("="), name = equals > 0 ? token.slice(0, equals) : token;
    if (!VALUED_OPTIONS.has(name)) { flags.add(token); continue; }
    const value = equals > 0 ? token.slice(equals + 1) : argv[++at];
    if (value === undefined) missing.push(name);
    else options.set(name, value);
  }
  const first = positionals[0];
  return { subcommand: first !== undefined && SUBCOMMANDS.has(first) ? first : null, positionals, flags, options, missing };
}

/** The flags, then the options, a subcommand was given and does not take; empty for a commit. */
export function foreignArguments(parsed: CheckArguments): string[] {
  if (parsed.subcommand === null) return [];
  const grammar = SUBCOMMAND_GRAMMAR[parsed.subcommand]!;
  return [...[...parsed.flags].filter(flag => !grammar.flags.includes(flag)),
    ...[...parsed.options.keys()].filter(option => !grammar.options.includes(option))];
}

/** The worker proof a command line asks for: a commit with `--dry-run` or `--owed-tests`, else null. */
export function proofMode(parsed: CheckArguments): "--dry-run" | "--owed-tests" | null {
  if (parsed.subcommand !== null) return null;
  return parsed.flags.has("--owed-tests") ? "--owed-tests" : parsed.flags.has("--dry-run") ? "--dry-run" : null;
}
