import {readFileSync} from 'node:fs';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {runAsCommand} from '../differential/command-entry/main.ts';
import {cargoMetadata,cargoRuntimeLinkageFromMetadata,cargoRuntimeRoots,type CargoRuntimeLinkage} from './cargo-inputs.ts';
import {fileInput} from './reader-inputs/main.ts';
import {rustBuildModules} from './rust-modules.ts';
import {bindRustRuntimeDeclarations,cargoRustRuntimeTargets,readRustRuntimeManifest,type RustInputTarget,type RustRuntimeManifest} from './rust-runtime-declarations.ts';
import {inspectRustRepoInputs,repoInputPaths,repoInputProblems,type RawInputSite} from './rust-repo-inputs.ts';
import {checkRustRuntimePathDebt} from './rust-runtime-path-debt.ts';
import {selectorTrackedFiles} from './rust-selector-inputs.ts';
import {gitArguments} from './git-arguments/main.ts';
import {infrastructureProbe} from './infrastructure-probe.ts';

const manifestFile=fileInput(new URL('./rust-runtime-inputs.json',import.meta.url));

export function checkRustRuntimeStructure(root:string,manifest:RustRuntimeManifest,inventory:readonly RustInputTarget[],linkage:CargoRuntimeLinkage,
  {tracked=new Set<string>(),checkDebt}: {tracked?:ReadonlySet<string>;
    checkDebt?:(raw:readonly RawInputSite[],packages:ReadonlyMap<string,ReadonlySet<string>>)=>void}={}):number{
  const declared=new Set([...manifest.targets.map(row=>row.target.source),...(manifest.readers??[]).map(row=>row.source)]);
  const roots=new Map<string,Set<string>>();
  for(const target of inventory)for(const row of cargoRuntimeRoots(linkage,target.source)){
    const packages=roots.get(row.target.source)??new Set<string>();
    packages.add(row.package);
    roots.set(row.target.source,packages);
  }
  const missing=new Set<string>(),sources=new Map<string,Set<string>>(),testMountedFiles=new Set<string>();
  // Walk past missing rows so a single verdict can name every unowned source.
  for(const [entry,packages] of roots){
    const build=rustBuildModules(root,entry,()=>true);
    for(const file of build.testMountedFiles)testMountedFiles.add(file);
    for(const path of build.files){
      const mounted=sources.get(path)??new Set<string>();
      for(const directory of packages)mounted.add(directory);
      sources.set(path,mounted);
      if(!declared.has(path))missing.add(path);
    }
  }
  if(missing.size){
    const cargoTargets=new Map(inventory.map(target=>[target.source,target]));
    const rows=[...missing].sort().map(source=>{
      const target=cargoTargets.get(source),declarations={imports:[],assets:[]};
      if(!target)return '  readers: '+JSON.stringify({source,declarations});
      const {name,kind}=target;
      return '  targets: '+JSON.stringify({target:{source,name,kind},declarations});
    });
    throw Error('Rust runtime inputs: add each missing row to its array in tooling/gate/rust-runtime-inputs.json\n'+rows.join('\n'));
  }
  const declarations=bindRustRuntimeDeclarations(manifest,inventory);
  const inspections=[...sources.keys()].sort().map(file=>inspectRustRepoInputs(file,readFileSync(join(root,file),'utf8'),
    {tracked,packages:sources.get(file)!,testMount:testMountedFiles.has(file)}));
  const problems=inspections.flatMap(row=>[...row.problems,...repoInputProblems(row.claims,declarations)]);
  if(problems.length)throw Error(problems.join('\n'));
  checkDebt?.(inspections.flatMap(row=>row.raw),sources);
  return roots.size;
}

runAsCommand(import.meta.url,()=>{
  const args=process.argv.slice(2);
  const record=args[0]==='--record',workingTree=args[0]==='--working-tree';
  if(args.length>1||args.length===1&&!record&&!workingTree)throw Error('usage: rust-runtime-structure.ts [--record | --working-tree]');
  const root=fileURLToPath(new URL('../..',import.meta.url));
  const manifest=readRustRuntimeManifest(fileURLToPath(manifestFile)),metadata=cargoMetadata(root);
  const inventory=[...cargoRustRuntimeTargets(metadata,root).values()].flat();
  const files=selectorTrackedFiles(root).map(row=>row.path);
  if(workingTree){
    const untracked=infrastructureProbe({purpose:'Rust runtime working-tree paths',command:'git',cwd:root,maxBuffer:64<<20,
      args:gitArguments(['ls-files','--others','--exclude-standard','-z'])}).stdout;
    for(const path of untracked.split('\0'))if(path)files.push(path);
  }
  const count=checkRustRuntimeStructure(root,manifest,inventory,cargoRuntimeLinkageFromMetadata(metadata,root),{
    tracked:repoInputPaths(files),
    checkDebt:(raw,packages)=>checkRustRuntimePathDebt(root,raw,packages,{record,workingTree}),
  });
  console.log(`Rust runtime inputs: reader declarations checked across ${count} Cargo roots`);
});
