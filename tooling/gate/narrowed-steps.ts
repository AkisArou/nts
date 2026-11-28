// The steps a landing ran narrowed: the tooling test files and the Rust test
// targets its change reaches (NTS_TOOLING_FILES, NTS_RUST_TARGETS, which only
// the landing's code sets). A narrowed run is a part of its step: its CPU and
// peak never stand for the whole step's recorded cost, bound or reservation.

/** The steps this run's environment narrowed. */
export function narrowedSteps(env:NodeJS.ProcessEnv):Set<string>{
  return new Set([...(env.NTS_TOOLING_FILES?['tooling']:[]),...(env.NTS_RUST_TARGETS?['tests']:[])]);
}

/** The planned steps whose observations stand for their whole step. */
export function wholeSteps(plan:readonly string[],env:NodeJS.ProcessEnv):string[]{
  const narrowed=narrowedSteps(env);
  return plan.filter(name=>!narrowed.has(name));
}
