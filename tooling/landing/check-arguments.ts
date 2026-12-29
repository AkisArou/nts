// check.ts's command line, parsed once: its subcommand, its positionals, its
// flags and its valued options. A valued option takes the next token as its
// value whatever that token looks like (or `--name=value`), so a value such as
// `--what --dry-run` is never read as a mode. Every dispatch reads this
// parse; none searches the raw arguments.

/** The options that take a value. */
export const VALUED_OPTIONS: ReadonlySet<string> = new Set(["--branch", "--issue", "--after", "--note", "--step", "--pid", "--what"]);

/**
 * What each subcommand takes besides its positionals. Any other flag or
 * option is refused before the subcommand acts: `withdraw <id> --dry-run`
 * must not withdraw as if the mode were not there.
 */
export const SUBCOMMAND_GRAMMAR: Readonly<Record<string, { flags: readonly string[]; options: readonly string[] }>> = {
  status: { flags: ["--json"], options: [] },
  serve: { flags: [], options: [] },
  withdraw: { flags: [], options: [] },
  retry: { flags: [], options: [] },
  rerun: { flags: [], options: ["--step"] },
  "wake-release": { flags: [], options: ["--pid", "--what"] },
};

/** What a commit takes: an unknown mode refuses, so that asking for one never queues the change. */
const COMMIT_GRAMMAR = { flags: ["--dry-run", "--no-wait", "--here", "--alone"], options: ["--branch", "--issue", "--after", "--note"] };

/** The subcommands; any other first positional is a commit. */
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

/** The flags, then the options, given to a subcommand or a commit that does not take them. */
export function foreignArguments(parsed: CheckArguments): string[] {
  const grammar = parsed.subcommand === null ? COMMIT_GRAMMAR : SUBCOMMAND_GRAMMAR[parsed.subcommand]!;
  return [...[...parsed.flags].filter(flag => !grammar.flags.includes(flag)),
    ...[...parsed.options.keys()].filter(option => !grammar.options.includes(option))];
}
