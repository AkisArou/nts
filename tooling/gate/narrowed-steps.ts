import {owedRustTargets} from './rust-target-reach.ts';

export const RUST_TEST_COMMON = 'workspace';
export const RUST_TEST_NATIVE = 'native';

/** Legacy aggregate observations have no selection provenance. */
export const hasLegacyAggregate = (name:string):boolean => name==='tests'||name==='tooling';

/** The steps this run's environment narrowed. */
export function narrowedSteps(env:NodeJS.ProcessEnv):Set<string>{
  return new Set([...(env.NTS_TOOLING_FILES||env.NTS_TOOLING_DEFERRED?['tooling']:[]),...(env.NTS_RUST_TARGETS?['tests']:[])]);
}

/**
 * The scheduling-history key a step's peaks are kept and forecast under. A
 * narrowed step runs only what its run's change reaches, so it keeps its own
 * key, `<step>-reached`, beside the whole step's: a landing's or a core's
 * reached `tooling` is forecast from reached runs of its own tree's kind,
 * never from a whole run's every file.
 */
export function historyKey(name:string,narrowed:ReadonlySet<string>):string{
  return narrowed.has(name)?`${name}-reached`:name;
}

/** The planned steps whose observations stand for their whole step. */
export function wholeSteps(plan:readonly string[],env:NodeJS.ProcessEnv):string[]{
  const narrowed=narrowedSteps(env);
  return plan.filter(name=>!narrowed.has(name));
}

/** The same roots Cargo's replay filter uses. Only whole runs need discovery. */
export function rustTestSelection(env:NodeJS.ProcessEnv,all:()=>readonly string[]):string[]{
  return [...new Set(owedRustTargets(env.NTS_RUST_TARGETS)??all())].sort();
}
