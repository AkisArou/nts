import {rulesFor} from './owed.mjs';
import type {SelectorObservations} from './owed.mjs';

export function selectorFixture(readers:Readonly<Record<string,readonly string[]>>={},rustInput:SelectorObservations['rustInput']=()=>false):SelectorObservations{
  const reach=new Map(Object.entries(readers).map(([path,steps])=>[path,new Set(steps)]));
  const empty=()=>new Map(),noReads={covering:()=>new Set<string>()};
  const unexpected=(name:string)=>()=>{throw Error('unexpected selector observation '+name);};
  return {
    graph:{reach,byteReaders:empty(),toolingReach:noReads,toolingHarness:noReads,rustReach:noReads,projectMatches:empty(),
      unavailableInputs:empty(),observationIndex:undefined,projectedIndex:undefined,membershipIndex:undefined,memberships:empty()},
    declared:path=>reach.has(path),rules:rulesFor,rustInput,
    crates:empty,crateOf:()=>null,embedded:empty,dependents:unexpected('dependents'),testDependents:unexpected('test dependents'),
    rustReach:unexpected('Rust target reach'),interopInputs:empty,corpusInputs:empty,
    toolingTestStep:unexpected('tooling test placement'),removedProjects:unexpected('removed project inputs'),
  };
}
