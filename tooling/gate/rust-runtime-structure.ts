import {fileURLToPath} from 'node:url';
import {runAsCommand} from '../differential/command-entry/main.ts';
import {cargoMetadata,cargoRuntimeLinkageFromMetadata,cargoRuntimeRoots,type CargoRuntimeLinkage} from './cargo-inputs.ts';
import {fileInput} from './reader-inputs/main.ts';
import {rustBuildModules} from './rust-modules.ts';
import {bindRustRuntimeDeclarations,cargoRustRuntimeTargets,readRustRuntimeManifest,type RustInputTarget,type RustRuntimeManifest} from './rust-runtime-declarations.ts';

const manifestFile=fileInput(new URL('./rust-runtime-inputs.json',import.meta.url));

export function checkRustRuntimeStructure(root:string,manifest:RustRuntimeManifest,inventory:readonly RustInputTarget[],linkage:CargoRuntimeLinkage):number{
  const declared=new Set([...manifest.targets.map(row=>row.target.source),...(manifest.readers??[]).map(row=>row.source)]);
  const roots=new Set(inventory.flatMap(target=>cargoRuntimeRoots(linkage,target.source).map(row=>row.target.source)));
  const missing=new Set<string>();
  // Walk past missing rows so a single verdict can name every unowned source.
  for(const entry of roots)for(const path of rustBuildModules(root,entry,()=>true).files){
    if(!declared.has(path))missing.add(path);
  }
  if(missing.size)throw Error('Rust runtime inputs: add missing reader declarations to tooling/gate/rust-runtime-inputs.json\n'+[...missing].sort().join('\n'));
  bindRustRuntimeDeclarations(manifest,inventory);
  return roots.size;
}

runAsCommand(import.meta.url,()=>{
  const root=fileURLToPath(new URL('../..',import.meta.url));
  const manifest=readRustRuntimeManifest(fileURLToPath(manifestFile)),metadata=cargoMetadata(root);
  const inventory=[...cargoRustRuntimeTargets(metadata,root).values()].flat();
  const count=checkRustRuntimeStructure(root,manifest,inventory,cargoRuntimeLinkageFromMetadata(metadata,root));
  console.log(`Rust runtime inputs: reader declarations checked across ${count} Cargo roots`);
});
