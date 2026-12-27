// The declared runtime inputs of a tree's Cargo targets, which rust-inputs
// coverage validates each capture against. Its own module, apart from the
// coverage decision and the selector it imports, so the declarations worker
// beside the tests (rust-input-declarations-worker.ts) loads only the graph it reads.
import {dirname,join} from 'node:path';
import {infrastructureProbe} from './infrastructure-probe.ts';
import {gitArguments} from './git-arguments/main.ts';
import {rustRuntimeInputGraph} from './rust-runtime-inputs.ts';
import {readRustRuntimeManifest} from './rust-runtime-declarations.ts';
import {RUST_RUNTIME_DECLARATIONS} from './rust-selector-selection.ts';
import {cargoRuntimeTargets} from './cargo-inputs.ts';
import {installationCatalogTrust} from '../inputs/dependency-inputs.ts';
import type {RuntimeTargetInputs} from './rust-input-validation.ts';

/** The declared runtime inputs of every Cargo target in this tree: the same
 * canonical graph selection reads. */
export function declaredRustInputs(root:string):Map<string,RuntimeTargetInputs>{
  const shared=dirname(infrastructureProbe({purpose:'Rust input declarations rev-parse',command:'git',
    args:gitArguments(['rev-parse','--path-format=absolute','--git-common-dir']),cwd:root}).stdout.trim());
  const graph=rustRuntimeInputGraph({sourceRoot:root,dependencyCatalog:installationCatalogTrust(shared,root),inventory:cargoRuntimeTargets(root),
    manifest:readRustRuntimeManifest(join(root,RUST_RUNTIME_DECLARATIONS)),nodeMajor:26});
  const targets=new Map<string,RuntimeTargetInputs>();
  try{for(const row of graph.describeAll())targets.set(row.target.source,{target:row.target,snapshot:row.snapshot});graph.assertComplete();}
  finally{graph.close();}
  return targets;
}
