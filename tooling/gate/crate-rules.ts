// Does every crate in the Cargo graph have a rule of its own in owed.mjs?
//
//   node tooling/gate/crate-rules.ts
//
// The selector adds a crate's own rules to every crate that links it, and a
// crate with none makes each of those owe the full gate (owed.mjs, crateRules).
// Its own tests and gate-inputs would see such a crate, but both run after
// landing: 3aa670f26c added tooling/bench-workload with no rule, landed, and
// the full check's core stayed red until a rule was added. This tree check
// asks the selector's own question of the selector's own crate set, so it
// refuses that change at landing, in well under a second.
//
// It judges the tree it lives in: the rules travel with this script, and the
// crates are that same tree's Cargo graph, under the landing's replay too.
import {resolve} from 'node:path';
import {fileURLToPath} from 'node:url';
import {runAsCommand} from '../differential/command-entry/main.ts';
import {ToolingInstrumentError} from './step-result.ts';
import {cargoCrates,crateRules,rulesFor} from './owed.mjs';

type Rules=(path:string,added:boolean)=>readonly {readonly steps:readonly unknown[];readonly full?:boolean}[];
type Crates=(root:string)=>ReadonlyMap<string,{readonly name:string}>;
export type CrateRuleCheck={readonly root:string;readonly crates:number;readonly problems:readonly string[]};

/** The tree this module judges: its own, never the shared checkout. */
export const CHECKED_ROOT=resolve(fileURLToPath(new URL('../..',import.meta.url)));

/** Each crate of `root`'s Cargo graph that no rule gives a reach of its own,
 * named with the rule it lacks. A graph that cannot be listed, or lists no
 * crate, is the instrument's failure, never a pass. */
export function checkCrateRules(root:string,rules:Rules=rulesFor,crates:Crates=cargoCrates):CrateRuleCheck{
  let graph:ReadonlyMap<string,{readonly name:string}>;
  try{graph=crates(root);}
  catch(error){
    if(error instanceof ToolingInstrumentError)throw error;
    throw new ToolingInstrumentError('tooling-setup',`crate-rules: cannot list the Cargo crate graph of ${root}: ${error instanceof Error?error.message:String(error)}`,{cause:error});
  }
  if(graph.size===0)throw new ToolingInstrumentError('tooling-setup',`crate-rules: the Cargo crate graph of ${root} lists no crate`);
  const problems=[...graph].filter(([directory])=>crateRules(directory,rules).length===0)
    .map(([directory,crate])=>`${crate.name} (${directory}): no rule in tooling/gate/owed.mjs owes a step for ${directory}/src/lib.rs, `
      +`so every crate that links it owes the full gate; add a RULES entry matching ${directory}/ with the steps its code reaches `
      +`(see "One rule per workspace crate" in owed.mjs)`)
    .sort();
  return {root,crates:graph.size,problems};
}

runAsCommand(import.meta.url,()=>{
  if(process.argv.length>2)throw Error('usage: node tooling/gate/crate-rules.ts');
  const result=checkCrateRules(CHECKED_ROOT);
  if(result.problems.length){
    console.error(`crate-rules: ${result.problems.length} of ${result.crates} crates in ${result.root} have no rule:\n${result.problems.join('\n')}`);
    return 1;
  }
  console.log(`crate-rules: every one of ${result.crates} crates in ${result.root} has a rule`);
  return 0;
});
