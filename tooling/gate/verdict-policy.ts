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

/** Exact program disagreements, kept visible until their outcome task is fixed. */
const PROGRAM_DISAGREEMENTS: Readonly<Record<string, string>> = Object.freeze({
  "typed-array-aliasing": "node 26 answers 302 for a resizable ArrayBuffer with maxByteLength 2^31-1 or 2^32-1; nts throws RangeError. The old 2 GiB address-space oracle bound made node fail too",
});

const JVM_PROGRAM_DISAGREEMENTS: typeof PROGRAM_DISAGREEMENTS = Object.freeze({
  ...PROGRAM_DISAGREEMENTS,
  "a-quiet-getter-beside-a-raising-one-in-an-access-family-control": "NTS4001: interface field accessor dispatch through getters requires JVM stateful interfaces; owned by #1196",
  "an-async-source-returned-through-an-empty-interface": "NTS4001: the nominal cast into the empty AsyncIterable target would fail JVM verification; owned by #995",
});

export function programDisagreements(backend: string): typeof PROGRAM_DISAGREEMENTS {
  return backend === "jvm" ? JVM_PROGRAM_DISAGREEMENTS : PROGRAM_DISAGREEMENTS;
}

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
