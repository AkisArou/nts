import {owedRustTargets} from './rust-target-reach.ts';

export const RUST_TEST_COMMON = 'workspace';
export const RUST_TEST_NATIVE = 'native';

/** Legacy aggregate observations have no selection provenance. */
export const hasLegacyAggregate = (name:string):boolean => name==='tests'||name==='tooling';

/** The steps this run's environment narrowed. */
export function narrowedSteps(env:NodeJS.ProcessEnv):Set<string>{
  return new Set([...(env.NTS_TOOLING_FILES||env.NTS_TOOLING_DEFERRED?['tooling']:[]),...(env.NTS_RUST_TARGETS?['tests']:[])]);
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
