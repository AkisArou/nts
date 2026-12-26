// Project discovery and parsed config inputs have one owner for selectors and staging.
import {createRequire} from 'node:module';
import {dirname,isAbsolute,join,relative,resolve,sep} from 'node:path';
import {captureToolchain,toolchainFact,toolchainDescriptor,type Capture,type InstalledTypeScript} from '../differential/oracle-toolchain.ts';
import {OracleFilesystem} from '../differential/oracle-filesystem.ts';
import {type HostObservation} from '../differential/oracle-runtime.ts';
import {prepareGeneratedProject,generatedProjectFact,type GeneratedProjectCapability} from './generated-project.ts';
import {projectMatch,type ProjectMatch,type ProjectRequest} from './project-discovery.ts';
import {projectAncestorAbsence,projectOwnerAncestorAbsence,type ProjectEnvironmentAbsence,type ProjectProgramProvenance} from './project-environment.ts';
import {projectDependencies,type InstalledProjectDependency} from './project-dependencies.ts';
import type {DependencyCatalogTrust} from '../inputs/dependency-catalog.ts';
import {readerObservationCapture,type CapturedReaderObservation} from './reader-observations.ts';
import {inCorpusRegion,CorpusRegionEscape,type CorpusProjects} from './corpus-region.ts';

export type ProjectInputs={configs:string[];roots:string[];modules:{path:string;imports:string[]}[];observations:HostObservation[];installedObservations:{observation:HostObservation;capability:InstalledTypeScript}[];
  /** Detached transaction outputs. Readers attach their own provenance;
   * physical identity capture is independent of the consuming Cargo target. */
  readerInputs:CapturedReaderObservation[];pinInputs:CapturedReaderObservation[];
  hostObservations:{observation:HostObservation;environment:ProjectEnvironmentAbsence}[];
  dependencyObservations:{observation:HostObservation;dependency:InstalledProjectDependency}[];pinObservations:HostObservation[];
  generatedObservations:{observation:HostObservation;capability:GeneratedProjectCapability}[];
  /** Present only while the installation catalog is pending: the installed
   * packages this Program itself classifies as external libraries. Their reads
   * stay ordinary observations; a materializing consumer owes the catalog. */
  installationReach?:InstallationReach;
  /** A 'declared' corpus read: its configs and roots, with no Program, so no
   * module edges; a consumer places the roots without entering them. */
  declared?:true;
  matches:ProjectMatch[];matchingEntries:string[]};
/** The Program's own external-library classification, named by its resolved
 * package identity where an import supplies one, else its package directory. */
export type InstallationReach={reason:string;packages:{package:string;file:string}[]};

type ProjectTransaction = {
  filesystem: OracleFilesystem;
  configs: Set<string>;
  generated: ReturnType<typeof prepareGeneratedProject>[];
  configEntries: Set<string> | null;
  referenceEntries: ReadonlySet<string> | null;
  matchingEntries: Set<string>;
  ordinaryEntries: Set<string>;
};

// An automatic-type lookup can reuse a reference glob's directory listing.
// The compiler's cache may report only the earlier filesystem callback.
function wildcardTypeRoots(options:import('typescript/sync').RawCompilerOptions,cwd:string):Set<string>{
  if(!options.types?.includes('*'))return new Set();
  if(options.typeRoots)return new Set(options.typeRoots.map(path=>resolve(cwd,path)));
  const roots=new Set<string>();
  for(let directory=options.configFilePath?dirname(options.configFilePath):cwd;;directory=dirname(directory)){
    roots.add(join(directory,'node_modules','@types'));
    if(dirname(directory)===directory)return roots;
  }
}
/** One graph owns one lazy SDK process. Every read still constructs a fresh
 * Program and filesystem transaction; no result or observation is cached.
 * `corpus` is a selector's policy for compiled-program reads
 * (tooling/gate/corpus-region.ts): 'declared' parses each config and builds
 * no Program, 'checked' builds it; both refuse a read outside the region. */
export function projectInputOwner(source:string,installed?:()=>Capture,generatedTemporaryParent?:string,dependencyCatalog:DependencyCatalogTrust|null=null,corpus?:CorpusProjects){
  const require=createRequire(import.meta.url);
  let api:import('typescript/sync').API|undefined,closed=false;
  let active:ProjectTransaction|undefined;
  const state=()=>{if(!active)throw Error('project input API has no active filesystem transaction');return active;};
  const owned=(path:string):string=>{
    const name=relative(source,path);
    if(name==='..'||name.startsWith('..'+sep)||resolve(source,name)!==path)throw Error('project input escapes source root: '+path);
    return name.split(sep).join('/');
  };
  function acquire(){
    if(api)return api;
    const {API}=require('typescript/sync') as typeof import('typescript/sync');
    const {serverFS}=require('typescript/fs') as typeof import('typescript/fs');
    return api=new API({cwd:source,fs:{
      directoryExists:path=>state().filesystem.directoryExists(path),fileExists:path=>state().filesystem.fileExists(path),
      getAccessibleEntries:path=>{
        const transaction=state();
        if(transaction.configEntries){
          transaction.configEntries.add(path);
          transaction.matchingEntries.add(path);
        }else if(!transaction.referenceEntries?.has(path)){
          transaction.ordinaryEntries.add(path);
        }
        return {...transaction.filesystem.getAccessibleEntries(path),symlinks:undefined};
      },
      realpath:path=>state().filesystem.realpath(path),stat:path=>state().filesystem.stat(path),writeFile:serverFS.error,removeFile:serverFS.error,
      readFile(path){
        const transaction=state(),bytes=transaction.filesystem.readFile(path);
        if(transaction.configEntries&&bytes!==null&&!path.split(sep).includes('node_modules')&&!transaction.generated.some(row=>row.config===path))transaction.configs.add(owned(path));
        return bytes??undefined;
      },
    }});
  }
  /** `checked`: a declared owner reads this compiled request checked anyway. */
  return {read(entries:readonly ProjectRequest[],compiled=false,checked=false,regionPolicy=corpus):ProjectInputs{
    if(closed)throw Error('project input owner is closed');
    if(active)throw Error('project input owner already has an active transaction');
    const policy=!compiled?undefined:checked&&regionPolicy?'checked':regionPolicy;
    const subject=entries.length===1?(entries[0]!.kind==='generated'?entries[0]!.directory:entries[0]!.path):entries.map(entry=>entry.path).join(', ');
    /** A corpus read outside the region refuses the change, by path. */
    const region=(path:string,how:string):void=>{
      const name=relative(source,path).split(sep).join('/');
      if(name==='..'||name.startsWith('../')||isAbsolute(name)||!inCorpusRegion(name))throw new CorpusRegionEscape(subject,isAbsolute(name)||name.startsWith('..')?path:name,how);
    };
    let programContext:ProjectProgramProvenance|undefined;
    const hostContexts=new Map<string,Set<ProjectProgramProvenance>>();
    const transaction:ProjectTransaction={filesystem:new OracleFilesystem(observation=>{
      if(!programContext||!projectAncestorAbsence(source,observation))return;
      const key=JSON.stringify([observation.kind,observation.path]),contexts=hostContexts.get(key)??new Set();
      contexts.add(programContext);hostContexts.set(key,contexts);
    }),configs:new Set(),configEntries:null,referenceEntries:null,generated:[],matchingEntries:new Set(),ordinaryEntries:new Set()};active=transaction;
    const matches:ProjectMatch[]=[];
    const {filesystem,configs}=transaction,roots=new Set<string>(),modules=new Map<string,Set<string>>();
    const externalFiles=new Map<string,string>(),externalPackages=new Map<string,string>();
    let captured:Capture|undefined;
    const toolchain=()=>captured??=installed?.()??captureToolchain(dirname(require.resolve('typescript/package.json')));
    let failure:{error:unknown}|undefined;
    try{
      const dependencies=projectDependencies(source,dependencyCatalog);
      const api=acquire(),ast=require('typescript/ast') as typeof import('typescript/ast');
      const projects = new Set<string>();
      const acquired = new Map<string,{parsed:ReturnType<typeof api.parseConfigFile>;entries:Set<string>;references:string[]}>();
      function acquireConfig(project:string){
        const existing=acquired.get(project);
        if(existing)return existing;
        const entries=new Set<string>();
        transaction.configEntries=entries;
        let parsed:ReturnType<typeof api.parseConfigFile>;
        try{parsed=api.parseConfigFile(project);}finally{transaction.configEntries=null;}
        if(policy){
          for(const file of parsed.fileNames)region(file,'includes');
          for(const reference of parsed.projectReferences??[])region(reference.path,'references');
          const options=parsed.options as {baseUrl?:unknown;typeRoots?:unknown;rootDir?:unknown;rootDirs?:unknown;paths?:unknown};
          const directory=dirname(project),base=typeof options.baseUrl==='string'?resolve(directory,options.baseUrl):directory;
          for(const root of [options.baseUrl,options.rootDir,...(Array.isArray(options.typeRoots)?options.typeRoots:[]),...(Array.isArray(options.rootDirs)?options.rootDirs:[])])
            if(typeof root==='string')region(resolve(directory,root),'resolves modules under');
          // A mapping's target resolves under its directory before the first wildcard.
          for(const targets of Object.values(options.paths&&typeof options.paths==='object'?options.paths as Record<string,unknown>:{}))
            for(const target of Array.isArray(targets)?targets:[])if(typeof target==='string')region(resolve(base,target.split('*')[0]!),'maps modules to');
        }
        const references=(parsed.projectReferences??[]).map(reference=>
          filesystem.runtimeKind(reference.path)==='directory'?join(reference.path,'tsconfig.json'):reference.path);
        const config={parsed,entries,references};
        acquired.set(project,config);
        return config;
      }
      function referencedEntries(project:string):Set<string>{
        const entries=new Set<string>(),seen=new Set([project]);
        const visit=(references:readonly string[])=>{
          for(const reference of references){
            if(seen.has(reference))continue;
            seen.add(reference);
            const config=acquireConfig(reference);
            for(const path of config.entries)entries.add(path);
            visit(config.references);
          }
        };
        visit(acquireConfig(project).references);
        return entries;
      }
      function compile(parsed:ReturnType<typeof api.parseConfigFile>,selected:readonly string[],description:string,request:ProjectRequest):void {
        if (parsed.errors.length) throw new Error("compiled input cannot be parsed: " + description + "\n" +
          parsed.errors.map(error => `TS${error.code}: ${error.text}`).join("\n"));
        for (const file of selected) roots.add(owned(file));
        // The pinned Program, with the original options, owns each usage's mode,
        // package goal, type attributes, ambient roots and actual resolved edges.
        // Installed SDK facts are retained below as a separate authenticated capability.
        const provenance:ProjectProgramProvenance={request:structuredClone(request),config:transaction.generated.some(row=>row.config===description)?request.path:owned(description),imports:[],types:[...(parsed.options.types??[])]};
        // createProgram opens the reachable reference configs again. Their
        // already observed glob directories keep the config acquisition role.
        const references=referencedEntries(description);
        const typeRoots=selected.length?wildcardTypeRoots(parsed.options,source):new Set<string>();
        for(const path of typeRoots)if(references.has(path))transaction.ordinaryEntries.add(path);
        transaction.referenceEntries=references;
        programContext=provenance;
        let program:ReturnType<typeof api.createProgram>|undefined;
        try{
        program=api.createProgram(selected,parsed.options as import('typescript/sync').RawCompilerOptions,
          {configFileParsingDiagnostics:parsed.errors,projectReferences:parsed.projectReferences});
          const captured=toolchain();
          const sourceFiles=program.getSourceFileNames(),byteFacts=new Map(filesystem.captured().filter(row=>row.kind==='file').map(row=>[row.path,row]));
          for(const file of sourceFiles){
            const byteFact=byteFacts.get(file);
            if(byteFact&&toolchainFact(captured,byteFact))continue;
            if(byteFact&&dependencies.state==='current'&&dependencies.match(byteFact))continue;
            const name=owned(file),sourceFile=program.getSourceFile(file);
            if(!sourceFile)throw Error('compiled Program source disappeared: '+file);
            if(dependencies.state==='pending'&&!externalFiles.has(name)){
              const metadata=program.getSourceFileMetadata(file);
              if(metadata?.isFromExternalLibrary)externalFiles.set(name,metadata.packageJsonDirectory?owned(metadata.packageJsonDirectory):name);
            }
            const edges=modules.get(name)??new Set<string>();modules.set(name,edges);
            for(const usage of sourceFile.imports){
              if(!ast.isStringLiteralLikeNode(usage))throw Error('compiled project import is not literal: '+file);
              const resolved=program.getResolvedModuleFromModuleSpecifier(usage,file),target=resolved?.resolvedFileName;
              if(!target){provenance.imports.push({source:name,specifier:usage.text});continue;}
              const fact=byteFacts.get(target);
              if(fact&&toolchainFact(captured,fact))continue;
              if(fact&&dependencies.state==='current'&&dependencies.match(fact))continue;
              const edge=owned(target);
              if(dependencies.state==='pending'&&resolved.isExternalLibraryImport&&resolved.packageId?.name)
                externalPackages.set(edge,resolved.packageId.version?resolved.packageId.name+'@'+resolved.packageId.version:resolved.packageId.name);
              edges.add(edge);
            }
            for(const reference of sourceFile.referencedFiles){
              const target=resolve(dirname(file),reference.fileName);
              if(program.getSourceFile(target))edges.add(owned(target));
            }
          }
        }finally{
          try{program?.dispose();}
          finally{programContext=undefined;transaction.referenceEntries=null;}
        }
      }
      function add(project: string,request:ProjectRequest): void {
        if (projects.has(project)) return;
        projects.add(project); if(!transaction.generated.some(row=>row.config===project))configs.add(owned(project));
        const {parsed,references}=acquireConfig(project);
        const generated=transaction.generated.find(row=>row.config===project);
        matches.push(projectMatch(source,generated?request:{kind:'config',path:owned(project)},parsed.fileNames));
        if(policy==='declared')for(const file of parsed.fileNames)roots.add(owned(file));
        else compile(parsed,parsed.fileNames,project,request);
        for(const reference of references)add(reference,request);
      }
      for(const entry of entries){
        const path=resolve(source,entry.path);owned(path);
        const generated=entry.kind==='generated'?prepareGeneratedProject({source,extends:entry.path,directory:entry.directory,include:entry.include,parent:generatedTemporaryParent}):undefined;
        if(generated)transaction.generated.push(generated);
        add(generated?.config??path,entry);
      }
      const capability=toolchainDescriptor(toolchain()),observations:HostObservation[]=[],installedObservations:ProjectInputs['installedObservations']=[],generatedObservations:ProjectInputs['generatedObservations']=[],hostObservations:ProjectInputs['hostObservations']=[],dependencyObservations:ProjectInputs['dependencyObservations']=[];
      for(const observation of filesystem.captured()){
        const generated=transaction.generated.find(row=>observation.path===row.capability.root||observation.path.startsWith(row.capability.root+sep));
        if(generated){
          if(!generatedProjectFact(generated.capability,observation))throw Error('unsupported generated project callback: '+observation.kind+' '+observation.path);
          generatedObservations.push({observation:structuredClone(observation),capability:structuredClone(generated.capability)});
        }else if(hostContexts.has(JSON.stringify([observation.kind,observation.path]))){
          // directoryExists=false alone also describes an ordinary file.
          // Require genuine absence, and retain that independent kind query.
          if(filesystem.runtimeKind(observation.path)!==null)throw Error('declared project external package path is present: '+observation.path);
          const environment:ProjectEnvironmentAbsence={kind:'project-environment-absence',source,programs:structuredClone([...hostContexts.get(JSON.stringify([observation.kind,observation.path]))!])};
          hostObservations.push({observation:structuredClone(observation),environment},
            {observation:{kind:'runtimeKind',path:observation.path,value:null},environment:structuredClone(environment)});
        }else if(toolchainFact(toolchain(),observation))installedObservations.push({observation:structuredClone(observation),capability});
        else if(dependencies.state==='current'){
          const dependency=dependencies.match(observation);
          if(dependency)dependencyObservations.push({observation:structuredClone(observation),dependency});
          else observations.push(structuredClone(observation));
        }
        else observations.push(structuredClone(observation));
      }
      // Every read inside the source tree, the configs' own and the Program's,
      // lies in the region. Reads outside it (the toolchain, a generated
      // config's private directory, ancestor absences) have their own owners.
      if(policy){
        for(const config of configs)region(resolve(source,config),'reads');
        for(const [module,edges]of modules){region(resolve(source,module),'reads');for(const edge of edges)region(resolve(source,edge),'imports');}
        for(const observation of filesystem.captured()){
          const name=relative(source,observation.path);
          if(name==='..'||name.startsWith('..'+sep)||isAbsolute(name))continue;
          // The root itself is every path's ancestor; only its listing is a read of it.
          if(name===''&&observation.kind!=='entries')continue;
          region(observation.path,observation.kind==='entries'?'lists':'looks up');
        }
      }
      const pinFilesystem=new OracleFilesystem();
      if(dependencyObservations.length&&dependencies.state==='current')for(const path of dependencies.pins)pinFilesystem.readFile(resolve(source,path));
      const matchingEntries=[...transaction.matchingEntries].filter(path=>!transaction.ordinaryEntries.has(path));
      const reader=readerObservationCapture(source);reader.add(observations,new Set(matchingEntries));
      if(compiled){
        const lookups=new OracleFilesystem(),ancestorLookups:string[]=[];
        for(const module of modules.keys()){
          if(/\.d\.[cm]?ts$/.test(module))continue;
          const physical=lookups.realpath(resolve(source,module)),name=relative(source,physical);
          if(name==='..'||name.startsWith('..'+sep)||isAbsolute(name))throw Error('compiled project module resolves outside source: '+module);
          const nearest=lookups.projectFor(physical);
          if(nearest){
            const name=relative(source,nearest);
            if(name==='..'||name.startsWith('..'+sep)||isAbsolute(name))throw Error('compiled project nearest config is outside source: '+nearest+' ('+module+')');
            lookups.readBytes(nearest);
          }else ancestorLookups.push(module);
        }
        const environment:ProjectEnvironmentAbsence={kind:'project-environment-absence',source,
          programs:entries.map(request=>({request:structuredClone(request),config:request.path,imports:[],types:[],ownerLookups:[...ancestorLookups]}))};
        const local:HostObservation[]=[];
        for(const observation of lookups.captured()){
          const name=relative(source,observation.path);
          if(name!=='..'&&!name.startsWith('..'+sep)&&!isAbsolute(name)){local.push(observation);continue;}
          if(!projectOwnerAncestorAbsence(source,observation)||lookups.runtimeKind(observation.path)!==null)
            throw Error('compiled project owner lookup has no genuine ancestor absence: '+observation.path);
          for(const fact of [observation,{kind:'runtimeKind' as const,path:observation.path,value:null}])hostObservations.push({observation:fact,environment});
        }
        reader.add(local);
      }
      const pinInputs=readerObservationCapture(source);pinInputs.add(pinFilesystem.captured());
      // A package is named by an import's resolved identity when any of its
      // files has one; types and triple-slash reach keep the package directory.
      const labels=new Map<string,string>(),reached=new Map<string,string>();
      const external=[...externalFiles].sort(([a],[b])=>a.localeCompare(b));
      for(const [file,directory]of external){const label=externalPackages.get(file);if(label&&!labels.has(directory))labels.set(directory,label);}
      for(const [file,directory]of external){const label=labels.get(directory)??directory;if(!reached.has(label))reached.set(label,file);}
      const installationReach:InstallationReach|undefined=dependencies.state==='pending'&&reached.size
        ?{reason:dependencies.reason,packages:[...reached].map(([name,file])=>({package:name,file}))}:undefined;
      return {configs:[...configs],roots:[...roots],modules:[...modules].map(([path,imports])=>({path,imports:[...imports]})),observations,installedObservations,generatedObservations,hostObservations,dependencyObservations,pinObservations:pinFilesystem.captured(),matches,
        readerInputs:reader.finish(),pinInputs:pinInputs.finish(),matchingEntries,
        ...(installationReach?{installationReach}:{}),...(policy==='declared'?{declared:true as const}:{})};
    }catch(error){failure={error};throw error;}
    finally{active=undefined;const failures:unknown[]=[];for(const generated of transaction.generated)try{generated.close();}catch(error){failures.push(error);}if(failures.length)throw new AggregateError(failure?[failure.error,...failures]:failures,'generated project cleanup failed',failure?{cause:failure.error}:undefined);}
  },close(){
    if(active)throw Error('project input owner cannot close an active transaction');
    if(closed)return;closed=true;api?.close();
  }};
}

/** A standalone call still gets an explicitly scoped owner. */
export function projectInputs(entries:readonly ProjectRequest[],source:string,installed?:()=>Capture):ProjectInputs{
  const owner=projectInputOwner(source,installed);
  try{return owner.read(entries);}finally{owner.close();}
}
