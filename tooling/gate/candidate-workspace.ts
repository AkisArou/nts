// A range's crate- and target-scoped obligations, resolved against the
// candidate's own Cargo workspace.
//
// The range selection unions both endpoints' rules (owed-range.ts), so a
// change cannot narrow its own checks. The base's rules read main's crate
// graph: a change that deletes or renames a crate still owes that crate's
// doctests and test targets there, though the candidate cannot build them.
// Cargo refuses a `-p` naming no package, and tests.mjs a target with no
// binary. Such a name is dropped here, and reported. Its dependants stay owed
// through the files the change touches. A name neither workspace has is a
// rule defect, never filtered.
import {resolve} from 'node:path';
import {cargoMetadata} from './cargo-inputs.ts';
import {cargoRustRuntimeTargets} from './rust-runtime-declarations.ts';
import type {Checks} from './checks.ts';

/** The package names Cargo resolves in a tree, and its unit-test targets by root source. */
export type CargoWorkspace={packages:ReadonlySet<string>;targets:ReadonlySet<string>};
/** What the base owes that the candidate no longer has: doctest crates, and Rust test targets by root source. */
export type AbsentFromCandidate={doctests:string[];rust:string[]};

/** `tree`'s workspace, from its own `cargo metadata`. */
export function cargoWorkspace(tree:string,env:NodeJS.ProcessEnv=process.env):CargoWorkspace{
  const metadata=cargoMetadata(tree,undefined,env),targets=new Set<string>();
  for(const rows of cargoRustRuntimeTargets(metadata,resolve(tree)).values())
    for(const row of rows)if(row.unitTests)targets.add(row.source);
  return {packages:new Set(metadata.packages.map(row=>row.name)),targets};
}

/** `checks` with every doctest crate and Rust test target the candidate lacks
 * removed, and what was removed. `workspace` reads an endpoint's workspace; it
 * is asked only when the checks name a crate or target, and the base only when
 * the candidate lacks one. A scope left empty drops its step: an empty scope
 * never becomes the whole step, which a null scope means. */
export function resolveInCandidate(checks:Checks,workspace:(endpoint:'base'|'candidate')=>CargoWorkspace):{checks:Checks;absent:AbsentFromCandidate}{
  const uses=(step:string)=>checks.steps==='all'||checks.steps.includes(step);
  const doctests=uses('doctests')&&checks.doctests?checks.doctests.split(/\s+/).filter(Boolean):[];
  const rust=uses('tests')&&checks.rust?checks.rust.split('\n').filter(Boolean):[];
  const absent:AbsentFromCandidate={doctests:[],rust:[]};
  if(!doctests.length&&!rust.length)return {checks,absent};
  const candidate=workspace('candidate');
  let base:CargoWorkspace|undefined;
  const keep=(names:string[],field:'packages'|'targets',what:string,dropped:string[])=>names.filter(name=>{
    if(candidate[field].has(name))return true;
    base??=workspace('base');
    if(!base[field].has(name))
      throw new Error(`the rules owe ${what} ${name}, which neither the base's nor the candidate's Cargo workspace has: a defect in owed.mjs's output`);
    dropped.push(name);
    return false;
  });
  const keptDoctests=keep(doctests,'packages','doctests of crate',absent.doctests);
  const keptRust=keep(rust,'targets','the Rust test target',absent.rust);
  if(!absent.doctests.length&&!absent.rust.length)return {checks,absent};
  const emptied=new Set([...(doctests.length&&!keptDoctests.length?['doctests']:[]),...(rust.length&&!keptRust.length?['tests']:[])]);
  return {absent,checks:{...checks,
    // The full gate keeps every step; an emptied scope there is the whole step.
    steps:checks.steps==='all'?'all':checks.steps.filter(step=>!emptied.has(step)),
    ...(doctests.length?{doctests:keptDoctests.length?keptDoctests.join(' '):null}:{}),
    ...(rust.length?{rust:keptRust.length?keptRust.join('\n'):null}:{})}};
}

/** One log line per kind of name the candidate no longer has. */
export function reportAbsent(absent:AbsentFromCandidate|undefined,report:(line:string)=>void):void{
  const tail='; its dependants stay owed through the touched files';
  if(absent?.doctests.length)report(`not in the candidate's Cargo workspace, dropped from doctests: ${absent.doctests.join(' ')}${tail}`);
  if(absent?.rust.length)report(`not in the candidate's Cargo workspace, dropped from the Rust test targets: ${absent.rust.join(' ')}${tail}`);
}
