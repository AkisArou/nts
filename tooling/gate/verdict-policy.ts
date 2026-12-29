// Standing verdict policy shared by ordinary landings and full runs. A skip
// stays a named SKIPPED result; acceptance never turns it into a PASS.
export const STANDING_GATE_POLICY = Object.freeze({
  NTS_GATE_ACCEPT_SKIP: "on-device",
});

export const NATIVE_COUNT_PROTOCOL = "1";
export const LEGACY_NATIVE_COUNTS_SKIP = "not measured: the full check at verified predates native counts";

/** The candidate's gate can accept this skip even when the controller predates the policy. */
export function acceptsLegacyNativeCountsSkip(step: string, reason: string, env: NodeJS.ProcessEnv): boolean {
  return step === "native-counts" && reason === LEGACY_NATIVE_COUNTS_SKIP && env.NTS_COUNT_PROTOCOL === undefined;
}

/**
 * One failure as the gate's failure identity names it
 * (`tooling/differential/comparison-failures.ts`), less its fixture and
 * backend: its kind, then its details.
 */
export type AllowedFailure = readonly [kind: string, ...details: string[]];

/**
 * A disagreement allowed only as the failures it was observed with. A row
 * whose identity holds any other failure (a timeout, invalid HIR, another
 * refusal) is red; failing in fewer of them is progress and passes.
 */
export type ScopedDisagreement = { readonly reason: string; readonly failures: readonly AllowedFailure[] };

/** Allowed by name alone (the older entries), or only as its observed failures. */
export type ProgramDisagreement = string | ScopedDisagreement;

export function disagreementReason(entry: ProgramDisagreement): string {
  return typeof entry === "string" ? entry : entry.reason;
}

/** Exact program disagreements, kept visible until their outcome task is fixed. */
const PROGRAM_DISAGREEMENTS: Readonly<Record<string, ProgramDisagreement>> = Object.freeze({
  "typed-array-aliasing": "node 26 answers 302 for a resizable ArrayBuffer with maxByteLength 2^31-1 or 2^32-1; nts throws RangeError. The old 2 GiB address-space oracle bound made node fail too",
});

const backendDeclined = (code: string, message: string): AllowedFailure =>
  ["backend_declined", JSON.stringify(["backend", code, message])];

/** The JVM's RegExp declines until #1541 for a program that only tests literals. */
const jvmRegExpLiteralDeclines = (literals: readonly string[]): AllowedFailure[] =>
  literals.map(name => backendDeclined("NTS4001",
    `a compiled RegExp literal's matcher (\`RegExpMatcher\`), which only C and LLVM generate (in \`${name}\`)`));

/**
 * The JVM's RegExp declines until #1541: `tested` calls `nts_regexp_test`,
 * and each of `literals` compiles a literal's matcher.
 */
const jvmRegExpDeclines = (tested: string, literals: readonly string[]): AllowedFailure[] => [
  backendDeclined("NTS4001", `a call to \`nts_regexp_test\`, which this backend has no name for -- the helper may exist in \`runtime/jvm\` already and be missing from the tables \`external\` consults, which is how the coercions were refused and how the networking intrinsics were (in \`${tested}\`)`),
  ...jvmRegExpLiteralDeclines(literals),
];

const JVM_PROGRAM_DISAGREEMENTS: typeof PROGRAM_DISAGREEMENTS = Object.freeze({
  ...PROGRAM_DISAGREEMENTS,
  "a-quiet-getter-beside-a-raising-one-in-an-access-family-control": "NTS4001: interface field accessor dispatch through getters requires JVM stateful interfaces; owned by #1196",
  "an-async-source-returned-through-an-empty-interface": "NTS4001: the nominal cast into the empty AsyncIterable target would fail JVM verification; owned by #995",
  "a-regexp-backreference-under-i": Object.freeze({
    reason: "NTS4001: RegExp literals and test are declined until JVM matchers land, owned by #1541",
    failures: jvmRegExpDeclines("matches", ["canonicalize", "captures", "repeats", "indices"]),
  }),
  "a-regexp-backreference-under-i-control": Object.freeze({
    reason: "NTS4001: RegExp literals and test are declined until JVM matchers land, owned by #1541",
    failures: jvmRegExpDeclines("matches", ["canonicalize", "captures", "repeats", "indices"]),
  }),
  "a-regexp-stored-in-erased-storage": Object.freeze({
    reason: "NTS4001: RegExp operations are declined on the JVM until its generated matchers land (`nts_regexp_test` and each literal's `RegExpMatcher`), owned by #1541",
    failures: jvmRegExpDeclines("tested", ["inAMapOfUnknown", "inARecordOfUnknown", "inAMapOfAUnion",
      "inASetOfAUnion", "inASetOfAnOptional", "concatenatedToAnOptional", "concatenatedToRegExps"]),
  }),
  "c-refusal-prunes-regexp-control": Object.freeze({
    reason: "NTS4001: RegExp literals are declined on the JVM until its generated matchers land (each literal's `RegExpMatcher`); owned by #1541",
    failures: jvmRegExpLiteralDeclines(["f", "surviving"]),
  }),
  "regexp-literal-test": Object.freeze({
    reason: "NTS4001: RegExp operations are declined on the JVM until its generated matchers land (`nts_regexp_test` and each literal's `RegExpMatcher`); owned by #1541",
    failures: jvmRegExpDeclines("matches", ["subject", "finiteRepeats", "priorityAndProgress", "identity",
      "utf16", "nestedRepeat", "erasedMatcher"]),
  }),
  "regexp-case-folding": Object.freeze({
    reason: "NTS4001: RegExp operations are declined on the JVM until its generated matchers land (`nts_regexp_test` and each literal's `RegExpMatcher`); owned by #1541",
    failures: jvmRegExpDeclines("matches", ["legacy", "unicode", "legacyClasses", "unicodeClasses",
      "properties", "searches"]),
  }),
  "regexp-unicode-property-escapes": Object.freeze({
    reason: "NTS4001: RegExp operations are declined on the JVM until its generated matchers land (`nts_regexp_test` and each literal's `RegExpMatcher`); owned by #1541",
    failures: jvmRegExpDeclines("matches", ["letters", "lettersControl", "negated", "aliases", "pairs",
      "pairsControl", "searches", "searchesControl", "sticky", "runs", "escapes", "escapesControl",
      "nothing", "nothingControl", "unicodeSets", "unicodeSetsControl", "classStrings", "classStringsControl",
      "unicodeSetsIgnoreCase", "unicodeSetsIgnoreCaseControl"]),
  }),
  "regexp-sticky-retry": Object.freeze({
    reason: "NTS4001: RegExp literals are declined on the JVM until its generated matchers land (each literal's `RegExpMatcher`); owned by #1541",
    failures: jvmRegExpLiteralDeclines(["stickyHit", "stickyAgain", "stickyMiss", "stickyUnicodeAtPair",
      "stickyUnicodeInsidePair", "stickyUnicodeAfterPair", "slidingHit", "slidingUnicode", "slidingUnicodeSkip",
      "emptySliding", "emptySticky", "emptyAlternatives", "emptyAlternativesSticky", "emptyFirstAlternative",
      "emptyLastAlternative", "endSticky", "endStickyAtEnd"]),
  }),
});

export function programDisagreements(backend: string): typeof PROGRAM_DISAGREEMENTS {
  return backend === "jvm" ? JVM_PROGRAM_DISAGREEMENTS : PROGRAM_DISAGREEMENTS;
}

type ProgramPartial = {
  readonly kind: "unavailable" | "runtime_declined";
  readonly count: number;
  readonly reason: string;
  readonly task: number;
};

/** Existing LLVM, LLVM-RC and JVM coverage gaps outside the source refusal registry. */
export const PROGRAM_PARTIALS: ReadonlyMap<string, ProgramPartial> = new Map([
  ["a-generic-interface-whose-member-returns-its-type-parameter", {kind: "unavailable", count: 5, reason: "generic interface result calls have no compiled binding", task: 1682}],
  ["a-local-const-in-every-kind-of-function", {kind: "unavailable", count: 58, reason: "two source call populations have no compiled binding", task: 1682}],
  ["module-evaluation", {kind: "unavailable", count: 1, reason: "one source call has no compiled binding", task: 1682}],
  ["module-functions", {kind: "unavailable", count: 29, reason: "one source function's calls have no compiled binding", task: 1682}],
  ["a-length-read-through-a-field", {kind: "runtime_declined", count: 29, reason: "the compiled field-length fixture declines calls at runtime", task: 1683}],
  ["array-from", {kind: "runtime_declined", count: 10, reason: "the compiled Array.from fixture declines calls at runtime", task: 1683}],
  ["arrays", {kind: "runtime_declined", count: 39, reason: "the compiled arrays fixture declines calls at runtime", task: 1683}],
  ["growable", {kind: "runtime_declined", count: 16, reason: "the compiled growable buffer fixture declines calls at runtime", task: 1683}],
  ["number-conversions", {kind: "runtime_declined", count: 1, reason: "the compiled number conversion fixture declines a call at runtime", task: 1683}],
  ["number-tostring-radix", {kind: "runtime_declined", count: 72, reason: "the compiled radix conversion fixture declines calls at runtime", task: 1683}],
  ["strings", {kind: "runtime_declined", count: 9, reason: "the compiled strings fixture declines calls at runtime", task: 1683}],
  ["super-on-a-typed-array", {kind: "runtime_declined", count: 12, reason: "the compiled typed array superclass fixture declines calls at runtime", task: 1683}],
  ["normalize-canonical", {kind: "runtime_declined", count: 7, reason: "out-of-range indexed reads in generated calls", task: 1296}],
  ["normalize-forms", {kind: "runtime_declined", count: 7, reason: "out-of-range indexed reads in generated calls", task: 1296}],
  ["an-array-of-references-grown-by-its-length", {kind: "runtime_declined", count: 174, reason: "the JVM refuses to grow an array by its length, so it has no holes", task: 1750}],
  ["an-array-of-subclasses-grown-through-its-base", {kind: "runtime_declined", count: 196, reason: "the JVM refuses to grow an array by its length, so it has no holes", task: 1750}],
  ["an-array-of-numbers-beside-a-grown-array-at-its-field-position", {kind: "runtime_declined", count: 16, reason: "the JVM refuses to grow an array by its length, so it has no holes", task: 1750}],
  ["promise-all-of-a-tuple", {kind: "runtime_declined", count: 14, reason: "`objects` reads a promise's absent value where nothing says whether it is `null` or `undefined`, which the run refuses by name", task: 1858}],
  ["a-key-an-object-may-lack", {kind: "unavailable", count: 29, reason: "`overAnother` lists the keys of `{ ...first, ...second }`, where either source may hold `depth`, and is refused by name", task: 1858}],
]);

/** The refusal a listed launch row must still decline with: its diagnostic's code and the start of its message, and the task that removes it. */
export type LaunchDecline = { readonly code: string; readonly refusal: string; readonly task: number };

/**
 * Launch rows whose whole program is refused by name, kept visible until the
 * task named beside each lands (`launch-agree`, tooling/differential/launch-agree.ts).
 * Shrink only: a listed case must still decline with exactly that refusal, and
 * one that agrees is red until its entry goes.
 */
export const LAUNCH_DECLINES: Readonly<Record<string, LaunchDecline>> = Object.freeze({
  "size-flight-planner": Object.freeze({ code: "NTS1001", refusal: "a constructor returning an object, which replaces the instance `new` would have answered", task: 991 }),
});

/**
 * Programs that run on another platform. An Apple or Windows interop project
 * builds on this host and runs on a Mac or a Windows machine; with none
 * reachable, or a toolchain or SDK missing, its build prints a SKIP line
 * saying so and exits 0, and its step passes without having run there. Each
 * platform names the step that runs its programs and the lines that mean they
 * did not run.
 */
export const PLATFORM_PROGRAMS: Readonly<Record<string, { step: string; notRun: RegExp }>> = Object.freeze({
  apple: { step: "interop", notRun: /\bSKIP (macos|ios|interop-on-mac)/ },
  windows: { step: "interop", notRun: /\bSKIP (windows|winui)-/ },
});

export type UnrunPolicy = { readonly platforms: readonly string[]; readonly policy: string };

/**
 * The platforms whose programs may stay unrun: a run whose only refusals for
 * them are their platform skips is not held for them. No Mac or Windows
 * machine is bought yet.
 */
export const PLATFORMS_UNRUN_OK: UnrunPolicy = Object.freeze({ platforms: Object.freeze(["apple", "windows"]), policy: "user policy 2026-10-23" });

export type UnrunPlatform = { platform: string; line: string; accepted: boolean };

/** The platforms whose programs `step`'s log says did not run, each with its first such line, and whether `policy` lets it stay unrun. */
export function unrunPlatforms(step: string, log: string, policy: UnrunPolicy = PLATFORMS_UNRUN_OK): UnrunPlatform[] {
  const lines = log.split("\n");
  return Object.entries(PLATFORM_PROGRAMS).filter(([, programs]) => programs.step === step).flatMap(([platform, programs]) => {
    const line = lines.find(text => programs.notRun.test(text));
    return line === undefined ? [] : [{ platform, line: line.trim(), accepted: policy.platforms.includes(platform) }];
  });
}
