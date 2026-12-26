import {gitArguments} from "./git-arguments/main.ts";
// Module membership, read from each source tree's own declarations.
// Literal relative import() is followed like a static import; computed imports
// (variables or interpolated templates) must be named as another entry.
import {lstatSync, readFileSync, realpathSync} from "node:fs";
import {dirname,isAbsolute, join, relative, resolve, sep} from "node:path";
import {fileURLToPath, pathToFileURL} from "node:url";
import {createRequire} from "node:module";
import {execFileSync} from "node:child_process";
import {createHash} from 'node:crypto';
import {SourceFacts} from './source-facts.ts';
import {captureToolchain,type Capture,type InstalledTypeScript} from '../differential/oracle-toolchain.ts';
import type {BuildModuleInputs} from './rust-modules.ts';
import {projectInputOwner,type ProjectInputs} from './project-inputs.ts';
import type {ProjectInputBatch,ProjectInputQuestion} from './project-input-batch.ts';
import type {ProjectMatch,ProjectRequest} from './project-discovery.ts';
import {projectRole,executableModuleSource,fixtureNamespaces,moduleMemberName,projectMemberPrefix,projectMemberOptions,relativeProjectInput,matchesModuleMember,directoryCandidates,type DataNamespaces,type DirectoryDeclaration,type ModuleDeclarations,type ReaderInput,type InputEntry,type OptionalFileDeclaration,type MembershipDeclaration,type ReaderContext,type ReaderProtocol} from './reader-inputs/main.ts';
import {directoryEntries,metadataParents,membershipIndex} from './reader-metadata.ts';
import {OracleFilesystem} from '../differential/oracle-filesystem.ts';
import {oracleNodePackageScopes,ORACLE_NODE_RESOLUTION_RECIPE,type HostObservation} from '../differential/oracle-runtime.ts';
import {captureReaderObservations,projectObservationCapture,readerBatchValidation} from './reader-observations.ts';
import type {ProjectEnvironmentAbsence} from './project-environment.ts';
import type {InstalledProjectDependency} from './project-dependencies.ts';
import {readDependencyCatalog,type DependencyCatalogTrust} from '../inputs/dependency-catalog.ts';
import {cargoInputNames,cargoDiscoveryPaths} from './cargo-input-population.ts';
import {dependencySourceNames} from '../inputs/dependency-source-candidates.ts';
import {gitStatusInputPopulation,installationStatusCandidates} from '../inputs/dependency-input-names.ts';
import type {GeneratedProjectCapability} from './generated-project.ts';
import type {CorpusProjects} from './corpus-region.ts';
export type {DirectoryDeclaration,ModuleDeclarations} from './reader-inputs/main.ts';
export type ReaderObservation={reader:string;context:ReaderContext;protocol:ReaderProtocol;observation:HostObservation;
  observationOnly?:true;
  environment?:ProjectEnvironmentAbsence;
  dependency?:InstalledProjectDependency;selectorOnly?:true;
  capability?:InstalledTypeScript|GeneratedProjectCapability;causes:{kind:HostObservation['kind'];path:string}[]};
/** The canonical graph owns derived facts; the declaration leaf has no parser
 * or oracle dependency in either import direction. */
/** An input population the graph cannot authenticate: a declared installation
 * population, or the installed packages a declared Program reaches, while the
 * installation catalog is unavailable. */
export type UnavailableInput={kind:'installation-inputs';reader:string;context:ReaderContext;reason:string}
  |{kind:'installed-package-reach';reader:string;context:ReaderContext;project:string;package:string;reason:string};
export type InstalledPackageReach=Extract<UnavailableInput,{kind:'installed-package-reach'}>;
/** The one wording of an unmet installed-package obligation; a materializing
 * consumer appends the remedy its own source owns. */
export function installedPackageReachMessage(row:Pick<InstalledPackageReach,'project'|'reader'|'package'|'reason'>):string{
  return 'fixture closure needs the installation catalog: declared Program '+row.project+' ('+row.reader+') reaches installed package '+row.package+'; '+row.reason;
}
/** Refused under 'refuse' before any source-parent check, carrying its rows. */
export class InstalledPackageReachUnavailable extends Error{
  readonly rows:readonly InstalledPackageReach[];
  constructor(rows:readonly InstalledPackageReach[]){super(installedPackageReachMessage(rows[0]!));this.name='InstalledPackageReachUnavailable';this.rows=rows;}
}
/** files selects committed changes; runtimeFiles also claims reads made only
 * by superset race guards. Placement and fixture reproduction are independent. */
export type InputSnapshot={files:string[];runtimeFiles?:string[];ownedFiles:string[];moduleFiles:string[];hostFiles:string[];placingFiles:string[];stagingFiles:string[];directories:DirectoryDeclaration[];
  unavailableInputs?:UnavailableInput[];
  optionalFiles:OptionalFileDeclaration[];memberships:MembershipDeclaration[];observations:ReaderObservation[];
  projectMatches:(ProjectMatch&{reader:string;context:ReaderContext})[]};

const SOURCE = fileURLToPath(new URL("../..", import.meta.url));
export type ByteInputDeclaration={reader:string;path:string};
export type ModuleDescriptionRequest={entries:readonly InputEntry[];buildModules?:BuildModuleInputs};
export type ModuleDescription={snapshot:InputSnapshot;byteInputs:ByteInputDeclaration[]};
export type ModuleClosureOptions = {sourceRoot?: string; directory?: (declaration: DirectoryDeclaration) => void;
  dependencyCatalog?:DependencyCatalogTrust|null;
  cargoWorkspaceManifests?:readonly string[];
  /** Fixture project roots whose local type source closure is reproduced in
   * addition to ordinary runtime inputs; never resolves installed packages. */
  localTypeEntries?:readonly string[];
  /** A selector retains an explicit any-change obligation. Every materializing
   * consumer instead refuses inputs whose population it cannot authenticate. */
  unavailableInputs?:'conservative'|'refuse';
  generatedTemporaryParent?:string;
  /** One selector's validated walks may share physical project reads. */
  projectInputs?:ProjectInputBatch;
  byteInput?:(declaration:ByteInputDeclaration)=>void;
  /** Only an actual Node invocation owner selects this versioned protocol. */
  nodeMajor?:26;
  /** A caller which already owns parsed source facts supplies detached edges. */
  declarations?:ReadonlyMap<string,ModuleDeclarations>;
  /** A selector's policy for compiled-program projects (corpus-region.ts).
   * Absent, every project builds its Program unchecked. */
  corpusProjects?:CorpusProjects;
  /** In a declared graph, the paths that may be new to it: the changed paths
   * and everything they reach by the caller's walk. A compiled-program request
   * whose declaring reader, or the catalogue listing it, is one of them is
   * built and checked like any 'checked' read. */
  corpusReaders?:ReadonlySet<string>;
  /** The file supplying `declarations`. When it is among `corpusReaders`,
   * every declaration may be new, so the graph reads its corpus projects checked. */
  declarationSource?:string};
/** A normalized absolute path names no `.`, `..` or empty segment. */
const UNNORMALIZED=/\/\.{0,2}(?:\/|$)/;
const inside = (root: string, path: string) => {
  if (sep === "/" && path.startsWith(root + "/") && !UNNORMALIZED.test(path.slice(root.length))) return true;
  const part = relative(root, path);
  return part !== ".." && !part.startsWith(".." + sep) && !isAbsolute(part);
};

/** Close only acquired owners; one cleanup failure cannot replace another. */
export function closeModuleGraphOwners(owners:readonly ({name:string;close:()=>void}|undefined)[]):void{
  const errors:Error[]=[];
  for(const owner of owners)if(owner)try{owner.close();}catch(error){errors.push(new Error('module graph '+owner.name+' close failed: '+String(error),{cause:error}));}
  if(errors.length)throw new AggregateError(errors,'module graph cleanup failed');
}

/** Runtime declarations, including re-exports and literal relative
 * import() calls. Data strings,
 * computed imports and package resolution cannot invent file inputs. Each
 * graph reads fresh bytes; closures share only this graph's parsed references.
 * Module-relative URL assets are declarations too. Dot-only positions are
 * anchors, while a directory asset declares its tracked files. Exact fileInput
 * bytes stay owned but do not enter imports; moduleFiles records that separate
 * traversal, including a later real module edge into previously owned bytes.
 * placingFiles retains every declared role except inspection-only membership,
 * including immutable project configs and inherited configs. */
export function moduleGraph(options: ModuleClosureOptions = {}) {
  // Input provisioning imports this module before node_modules exists. Only a
  // caller actually walking a graph needs the already provisioned parser.
  const require = createRequire(import.meta.url);
  const {API} = require("typescript/sync") as typeof import("typescript/sync");
  const root = realpathSync(options.sourceRoot ?? SOURCE);
  if(options.nodeMajor!==undefined&&!ORACLE_NODE_RESOLUTION_RECIPE.nodeMajors.includes(options.nodeMajor))
    throw Error('unsupported host module Node recipe: '+String(options.nodeMajor));
  const references = new Map<string,ModuleDeclarations>();
  const sourceInputs=new Map<string,string>();
  const sourceTexts=new Map<string,string>();
  // The same graph owns parsed source bytes and their source-file identity.
  // Namespace/host promotion reuses that identity without repeating realpath.
  // Captured protocol observations have their own fresh read/validation path.
  const ownedSources=new Set<string>();
  const hostImports=new Map<string,Set<string>>();
  const localTypeImports=new Map<string,readonly string[]>();
  let tracked: string[] | undefined;
  // A graph owns one tracked inventory. Contexts select from that inventory;
  // they never need to rescan every tracked path for the same directory.
  const directoryFiles=new Map<string,string[]>(),memberFiles=new Map<string,Map<string,string[]>>();
  let metadataIndex:ReturnType<typeof membershipIndex>|undefined;
  // One Git status population per exact path list over the batch's tracked
  // inventory; it lives for one withDescriptions batch and never crosses one.
  const statusPopulations=new Map<string,ReturnType<typeof gitStatusInputPopulation>>();
  // A batch answers each optional path's presence once; its validation
  // re-reads every one before the batch returns.
  const presences=new Map<string,boolean>();
  const sourceFiles=()=>tracked??=execFileSync("git",gitArguments(["ls-files","-z","--cached"]),{cwd:root,encoding:"utf8",maxBuffer:64<<20}).split("\0").filter(Boolean);
  function membersOf(directory:string,member?:string):string[]{
    let files=directoryFiles.get(directory);
    if(!files){
      tracked=sourceFiles();
      const prefix=directory?directory+'/':'';
      files=prefix?tracked.filter(file=>file.startsWith(prefix)):tracked;
      directoryFiles.set(directory,files);
    }
    if(!member)return files;
    let selections=memberFiles.get(directory);
    if(!selections){selections=new Map();memberFiles.set(directory,selections);}
    let selected=selections.get(member);
    if(!selected){
      selected=files.filter(file=>matchesModuleMember(directory?file.slice(directory.length+1):file,member));
      selections.set(member,selected);
    }
    return selected;
  }
  let api:import('typescript/sync').API|undefined,toolchain:Capture|undefined,projects:ReturnType<typeof projectInputOwner>|undefined;
  let closed=false,batching=false;
  const installed=()=>toolchain??=captureToolchain(resolve(require.resolve('typescript/package.json'),'..'));
  function parseSource<T>(path:string,read:(facts:SourceFacts)=>T):T{
    let source=sourceTexts.get(path);
    if(source===undefined){
      const bytes=readFileSync(path);source=bytes.toString('utf8');sourceTexts.set(path,source);
      sourceInputs.set(relative(root,path).split(sep).join('/'),createHash('sha256').update(bytes).digest('hex'));
    }
    api??=new API({cwd:root});
    const lease=api.createSourceFile(path,source);
    try{return read(new SourceFacts(relative(root,path).split(sep).join('/'),source,lease.sourceFile));}
    finally{lease.dispose();}
  }
  function localImports(path:string):readonly string[]{
    const known=localTypeImports.get(path);if(known)return known;
    if(options.declarations?.has(relative(root,path).split(sep).join('/')))throw Error('local type inputs require parsed source facts: '+path);
    return parseSource(path,facts=>{const imports=facts.localTypeImports();localTypeImports.set(path,imports);return imports;});
  }
  function parsed(path: string) {
    const known = references.get(path);
    if (known) return known;
    const supplied=options.declarations?.get(relative(root,path).split(sep).join('/'));
    if(supplied){references.set(path,supplied);hostImports.set(path,new Set(supplied.imports));return supplied;}
    return parseSource(path,facts=>{
      const result=facts.moduleDeclarations();
      hostImports.set(path,new Set(facts.hostModuleImports()));
      localTypeImports.set(path,facts.localTypeImports());
      references.set(path,result);return result;
    });
  }
  type ProjectRead=((request:ProjectRequest,context:ReaderContext,compiled:boolean,checked:boolean)=>ProjectInputs)
    & {prepare?:(questions:readonly ProjectInputQuestion[])=>void};
  const suppliedChanged=options.declarationSource!==undefined&&options.corpusReaders?.has(options.declarationSource)===true;
  const corpusPolicy=options.corpusProjects&&suppliedChanged?'checked':options.corpusProjects;
  const projectQuestion=(request:ProjectRequest,compiled:boolean,checked:boolean):ProjectInputQuestion=>{
    const corpus=compiled?(checked&&corpusPolicy?'checked':corpusPolicy):undefined;
    return {request,compiled,...(corpus?{corpus}:{})};
  };
  const readProject:ProjectRead=(request,_context,compiled,checked)=>(projects??=projectInputOwner(root,installed,options.generatedTemporaryParent,options.dependencyCatalog??null,corpusPolicy)).read([request],compiled,checked);
  function describe(entries:readonly InputEntry[],reportDirectory:ModuleClosureOptions['directory']=options.directory,reportByteInput:ModuleClosureOptions['byteInput']=options.byteInput,buildModules?:BuildModuleInputs):InputSnapshot {
    return describeUsing(entries,reportDirectory,reportByteInput,buildModules,readProject);
  }
  function describeUsing(entries:readonly InputEntry[],reportDirectory:ModuleClosureOptions['directory'],reportByteInput:ModuleClosureOptions['byteInput'],buildModules:BuildModuleInputs|undefined,projectRead:ProjectRead):InputSnapshot {
    if(closed)throw Error('module graph is closed');
    if(batching&&projectRead===readProject)throw Error('module graph already has an active batch');
    const runtimeFiles=new Set<string>();
    const files=new Set<string>(),owned=new Set<string>(),moduleFiles=new Set<string>(),hostFiles=new Set<string>(),placing=new Set<string>(),staging=new Set<string>(),directories:DirectoryDeclaration[]=[];
    const optionalFiles:OptionalFileDeclaration[]=[],memberships:MembershipDeclaration[]=[];
    const observations:ReaderObservation[]=[];
    const projectMatches:InputSnapshot['projectMatches']=[];
    const unavailableInputs:UnavailableInput[]=[];
    type Context={entry:string;namespaces:DataNamespaces;entered:Set<string>;host:Set<string>;owned:Set<string>;projects:Set<string>;data:Set<string>;
      localTypes?:true;projectRole?:import('./reader-inputs/main.ts').ProjectRole;compiledImports?:ReadonlyMap<string,readonly string[]>};
    const contexts=new Map<string,Context>();
    let declaringChange=false;
    const programCaptures=new Map<string,{reader:string;context:ReaderContext;capture:ReturnType<typeof projectObservationCapture>}>();
    const prefix=root+sep;
    // A normalized path under the root is its own suffix; anything else takes path.relative.
    const nameOf=(path:string)=>sep==='/'&&path.startsWith(prefix)&&!UNNORMALIZED.test(path.slice(root.length))?path.slice(prefix.length):relative(root,path).split(sep).join('/');
    function projectCapture(context:Context,reader:string){
      const key=JSON.stringify([reader,context.entry,context.namespaces]);
      let owner=programCaptures.get(key);
      if(!owner){owner={reader,context:{entry:context.entry,dataNamespaces:context.namespaces},capture:projectObservationCapture(root)};programCaptures.set(key,owner);}
      return owner.capture;
    }
    const observe=(context:Context,reader:string,protocol:ReaderObservation['protocol'],rows:HostObservation[],matchingEntries:ReadonlySet<string>=new Set())=>{
      if(protocol==='project'){
        for(const path of projectCapture(context,reader).add(rows,matchingEntries))if(inside(root,path))visit(context,path,false,false,false);
        return;
      }
      for(const captured of captureReaderObservations(root,rows)){
        if(captured.observation.kind==='file'&&captured.observation.value!==null&&inside(root,captured.observation.path))
          visit(context,captured.observation.path,false,false,false);
        observations.push({reader,context:{entry:context.entry,dataNamespaces:context.namespaces},protocol,...captured});
      }
    };
    const observeFileLink=(context:Context,reader:string,path:string)=>{
      if(options.nodeMajor===undefined)return;
      const filesystem=new OracleFilesystem();
      filesystem.readlink(path);
      observe(context,reader,'filesystem',filesystem.captured());
    };
    function presence(path:string,name:string):boolean{
      const known=batching?presences.get(path):undefined;if(known!==undefined)return known;
      metadataParents(root,path,'optional file');
      let stat:ReturnType<typeof lstatSync>|undefined;
      try{stat=lstatSync(path);}catch(error){if((error as NodeJS.ErrnoException).code!=='ENOENT')throw error;}
      if(stat&&(!stat.isFile()||stat.isSymbolicLink()))throw Error('optional file input is not a regular file: '+name);
      if(batching)presences.set(path,!!stat);
      return !!stat;
    }
    function optionalPresence(context:Context,reader:string,path:string,inspectionOnly=false,observationOnly=false):boolean{
      const name=nameOf(path),present=presence(path,name);
      optionalFiles.push({reader,path:name,present,context:{entry:context.entry,dataNamespaces:context.namespaces},...(inspectionOnly?{inspectionOnly:true as const}:{}),...(observationOnly?{observationOnly:true as const}:{})});
      // Even an absent candidate may become bytes in the next source tree.
      if(!observationOnly)reportByteInput?.({reader,path:name});
      if(present)visit(context,path,false,false,false,false,!inspectionOnly,!observationOnly);
      return present;
    }
    function projectRequestFor(reader:string,path:string,input:ReaderInput,optional:(path:string)=>boolean):ProjectRequest{
      const entry=nameOf(path);
      if(input.kind!=='generated-project')return {kind:'config',path:entry};
      if(typeof input.directory!=='string'||input.include!=='directory'&&input.include!=='typescript-tree')throw Error('generated project has no exact include recipe: '+reader);
      const directory=fileURLToPath(new URL(relativeProjectInput(input.directory),pathToFileURL(path)));
      if(!inside(root,directory))throw Error('generated project directory escapes source root: '+reader);
      const supplied=join(directory,'tsconfig.json');
      return optional(supplied)?{kind:'config',path:nameOf(supplied)}:{kind:'generated',path:entry,directory:nameOf(directory),include:input.include};
    }
    const checkedProject=(reader:string,compiled:boolean)=>
      declaringChange||corpusPolicy==='declared'&&compiled&&options.corpusReaders?.has(reader)===true;
    type PopulationMember={path:string;input:ReaderInput;required?:string};
    /** Prepare only the Programs. The ordinary walk records membership,
     * optional inputs, per-reader attribution and failures in source order. */
    function projectPopulation(context:Context,reader:string,members:()=>Iterable<PopulationMember>):void{
      if(projectRead.prepare){
        const questions:ProjectInputQuestion[]=[];
        try{
          for(const {path,input,required}of members()){
            if(required&&!presence(required,nameOf(required)))continue;
            if(!inside(root,path))break;
            const compiled=projectRole(input.role)==='compiled-program';
            const request=projectRequestFor(reader,path,input,file=>presence(file,nameOf(file)));
            questions.push(projectQuestion(request,compiled,checkedProject(reader,compiled)));
          }
        }catch{
          // A population may contain a bad name or a broken optional input.
          // Replay that lookup at its ordinary position after earlier Programs.
        }
        projectRead.prepare(questions);
      }
      for(const {path,input,required}of members()){
        if(required&&!optionalPresence(context,reader,required))continue;
        asset(context,reader,path,input,false);
      }
    }
    function asset(context:Context,reader:string,path:string,input:ReaderInput,host=true):void {
      // Directory URLs may carry a trailing separator. These root descriptors
      // have one lexical representation before containment or equality checks.
      if(['installation-inputs','cargo-inputs','dependency-source-inputs','installation-status-inputs'].includes(input.kind))path=resolve(path);
      if (!inside(root, path)) throw new Error("asset escapes source root: " + path);
      const kind=input.kind;
      if(['project-config','project-choice','project-catalogue','project-members','generated-project'].includes(kind))projectRole(input.role);
      // Accepted main blobs have no candidate filesystem or staging role.
      if(kind==='accepted-revision')return;
      if(kind==='installation-inputs'||kind==='cargo-inputs'||kind==='dependency-source-inputs'||kind==='installation-status-inputs'){
        if(path!==root)throw Error(kind+' must name the canonical source root: '+reader);
        const statusPopulation=(paths:readonly string[],observationOnly=false)=>{
          const key=JSON.stringify(paths);
          let population=statusPopulations.get(key);
          if(!population){population=gitStatusInputPopulation(paths,sourceFiles());statusPopulations.set(key,population);}
          for(const name of population.files)optionalPresence(context,reader,resolve(root,name),reader!=='<entry>',observationOnly);
          for(const name of population.controls)optionalPresence(context,reader,resolve(root,name),reader!=='<entry>',observationOnly);
          for(const directory of population.directories){
            const row:DirectoryDeclaration={reader,directory,kind:'inspection',files:population.files.filter(file=>file.startsWith(directory+'/')),context:{entry:context.entry,dataNamespaces:{...context.namespaces}}};
            directories.push(row);reportDirectory?.(row);
          }
        };
        if(kind==='dependency-source-inputs'){
          // The graph's own tracked inventory: the same `ls-files --cached` population.
          statusPopulation(dependencySourceNames(sourceFiles()),true);
        }else if(kind==='installation-status-inputs'){
          statusPopulation(installationStatusCandidates(sourceFiles(),path=>readFileSync(resolve(root,path),'utf8')));
        }else if(kind==='cargo-inputs'){
          const inputs=cargoInputNames(sourceFiles().map(path=>({path})));
          for(const name of inputs)visit(context,resolve(root,name),false,false,false);
          const manifests=options.cargoWorkspaceManifests??inputs.filter(path=>/(^|\/)Cargo\.toml$/.test(path));
          const discovery=cargoDiscoveryPaths(manifests,path=>readFileSync(resolve(root,path),'utf8'));
          const filesystem=new OracleFilesystem();
          for(const name of discovery.files){
            const candidate=resolve(root,name);
            filesystem.inputIdentity(candidate,root);
            filesystem.stat(candidate);
          }
          for(const name of discovery.directories){
            const candidate=resolve(root,name);
            filesystem.inputIdentity(candidate,root);
            if(filesystem.directoryExists(candidate)){
              filesystem.stat(candidate);
              filesystem.runtimeEntries(candidate);
            }
          }
          observe(context,reader,'filesystem',filesystem.captured());
        }else{
          const installed=readDependencyCatalog(options.dependencyCatalog??null,root);
          if(installed.state!=='current'){
            if(options.unavailableInputs!=='conservative')throw Error('installation input population is unavailable: '+installed.reason);
            unavailableInputs.push({kind,reader,context:{entry:context.entry,dataNamespaces:{...context.namespaces}},reason:installed.reason});return;
          }
          for(const pin of [...installed.catalog.identity.inputs,...installed.catalog.recipes])optionalPresence(context,reader,resolve(root,pin.path));
        }
        return;
      }
      if(kind==='conservative'){
        if(path!==root)metadataParents(root,path,'conservative directory');
        const filesystem=new OracleFilesystem(),members:string[]=[];
        filesystem.inputIdentity(path,root,false);
        const walk=(directory:string,mayBeAbsent=false):void=>{
          const type=filesystem.runtimeKind(directory);
          if(type===null&&mayBeAbsent)return;
          if(type!=='directory')throw Error('conservative directory traversal is not an owned directory: '+nameOf(directory));
          const entries=directoryEntries(directory),names=filesystem.runtimeEntries(directory);
          if(JSON.stringify(entries.map(row=>row.name).sort())!==JSON.stringify([...names].sort()))throw Error('conservative directory changed during traversal: '+nameOf(directory));
          for(const entry of entries){
            const target=join(directory,entry.name),type=filesystem.runtimeKind(target);
            if(type!==entry.type)throw Error('conservative input changed during traversal: '+nameOf(target));
            if(type==='directory')walk(target);
            else if(type==='file'){visit(context,target,false,false,false);members.push(nameOf(target));}
            else throw Error('conservative traversal refuses symbolic or unsupported input: '+nameOf(target));
          }
        };
        walk(path,true);observe(context,reader,'filesystem',filesystem.captured());
        const row:DirectoryDeclaration={reader,directory:nameOf(path),kind:'conservative',files:members.sort(),context:{entry:context.entry,dataNamespaces:{...context.namespaces}}};
        directories.push(row);reportDirectory?.(row);return;
      }
      if(kind==='directory-candidates'){
        const candidates=directoryCandidates(pathToFileURL(path),input.candidates!).candidates;
        asset(context,reader,path,{kind:'membership',path:input.path},false);
        const entries=directoryEntries(path),filesystem=new OracleFilesystem();
        for(const entry of entries)if(filesystem.directoryExists(join(path,entry.name))){
          for(const candidate of candidates){
            const target=join(path,entry.name,candidate.name);
            if(candidate.kind==='optional-file')optionalPresence(context,reader,target);
            else if(candidate.kind==='file-exists')filesystem.fileExists(target);
            else if(candidate.kind==='directory-exists')filesystem.directoryExists(target);
            else{
              const identity=filesystem.inputIdentity(target,root);
              if(!inside(root,identity.path))throw Error('directory candidate resolves outside source root: '+target);
              // Path::exists follows links and accepts every existing kind;
              // fileExists deliberately answers the different is_file query.
              if(identity.state==='resolved')filesystem.runtimeKind(identity.path);
            }
          }
        }
        observe(context,reader,'filesystem',filesystem.captured());
        if(JSON.stringify(directoryEntries(path))!==JSON.stringify(entries))throw Error('directory candidate population changed during discovery: '+nameOf(path));
        return;
      }
      if(kind==='project-choice'){
        if(!Array.isArray(input.alternatives))throw Error('project choice has no relative alternatives: '+reader);
        const candidates=[path,...input.alternatives.map(value=>fileURLToPath(new URL(relativeProjectInput(value),pathToFileURL(path))))];
        if(candidates.some(candidate=>!inside(root,candidate)))throw Error('project choice escapes source root: '+reader);
        for(const candidate of candidates)if(optionalPresence(context,reader,candidate)){
          asset(context,reader,candidate,{kind:'project-config',path:'',role:input.role},false);return;
        }
        throw Error('project choice has no present config: '+reader);
      }
      if(kind==='project-catalogue'){
        if(typeof input.directory!=='string')throw Error('project catalogue has no directory: '+reader);
        asset(context,reader,path,{kind:'file',path:input.path},false);
        const directory=fileURLToPath(new URL(relativeProjectInput(input.directory),pathToFileURL(path)));
        if(!inside(root,directory))throw Error('project catalogue directory escapes source root: '+reader);
        // Catalogue bytes are immutable. Only the choosing source's parser
        // selects these configs; no adjacent directory becomes a byte grant.
        const text=readFileSync(path,'utf8');
        // A changed catalogue declares its projects anew, whoever reads it.
        const outer=declaringChange;declaringChange||=options.corpusReaders?.has(nameOf(path))===true;
        try{
          projectPopulation(context,reader,function*():Iterable<PopulationMember>{
            const names=new Set<string>();
            for(const [index,line]of text.split(/\r?\n/).entries()){
              if(!line||line.startsWith('#'))continue;
              const fields=line.split('\t');
              if(fields.length!==5)throw Error('project catalogue needs five columns: '+nameOf(path)+':'+(index+1));
              const name=moduleMemberName(fields[0]);
              if(names.has(name))throw Error('project catalogue repeats a project: '+name);names.add(name);
              yield {path:join(directory,name,'tsconfig.json'),input:{kind:'project-config',path:'',role:input.role}};
            }
          });
        }finally{declaringChange=outer;}
        if(readFileSync(path,'utf8')!==text)throw Error('project catalogue changed during discovery: '+nameOf(path));
        return;
      }
      if(kind==='project-members'){
        const prefix=projectMemberPrefix(input.prefix);
        const names=['optional','member','defaultConfig','include'] as const;
        const supplied=names.filter(key=>input[key]!==undefined);
        const recipe=projectMemberOptions(supplied.length?Object.fromEntries(supplied.map(key=>[key,input[key]])):undefined);
        const directory=nameOf(path);
        if(Object.hasOwn(context.namespaces,directory)){
          metadataParents(root,path,'fixture project population');const stat=lstatSync(path);
          if(!stat.isDirectory()||stat.isSymbolicLink()||!inside(root,realpathSync(path)))throw Error('fixture project population is not an owned directory: '+directory);
          context.data.add(directory);
          const row:DirectoryDeclaration={reader,directory,kind:'data',files:[],context:{entry:context.entry,dataNamespaces:context.namespaces},fixture:{entry:context.entry,owner:context.namespaces[directory]!}};
          directories.push(row);reportDirectory?.(row);return;
        }
        asset(context,reader,path,{kind:'membership',path:input.path},false);
        const entries=directoryEntries(path),filesystem=new OracleFilesystem();
        projectPopulation(context,reader,function*():Iterable<PopulationMember>{
          for(const entry of entries)if(entry.name.startsWith(prefix)){
            const directory=join(path,entry.name),config=join(directory,'tsconfig.json');
            if(recipe.member){
              if(entry.type!=='directory')continue;
              const defaultConfig=resolve(path,recipe.defaultConfig!);
              yield {path:defaultConfig,required:join(directory,recipe.member),input:{kind:'generated-project',path:'',role:input.role,
                directory:relative(dirname(defaultConfig),directory).split(sep).join('/')||'.',include:recipe.include}};
            }else if(!input.optional||filesystem.fileExists(config))yield {path:config,input:{kind:'project-config',path:'',role:input.role}};
          }
        });
        if(input.optional)observe(context,reader,'project',filesystem.captured());
        if(JSON.stringify(directoryEntries(path))!==JSON.stringify(entries))throw Error('project member population changed during discovery: '+nameOf(path));
        return;
      }
      if(kind==='optional-file'||kind==='optional-module'){
        const present=optionalPresence(context,reader,path);
        if(kind==='optional-file')observeFileLink(context,reader,path);
        else if(present)visit(context,path,true,true,host||buildModules?.files.has(reader)===true);
        return;
      }
      if(kind==='membership'){
        if(path!==root)metadataParents(root,path,'membership input');
        const stat=lstatSync(path);
        if(!stat.isDirectory()||stat.isSymbolicLink()||!inside(root,realpathSync(path)))
          throw Error('membership input is not an owned directory: '+nameOf(path));
        memberships.push({reader,directory:nameOf(path),entries:directoryEntries(path),context:{entry:context.entry,dataNamespaces:context.namespaces}});
        return;
      }
      if(kind==='fixture'){
        const namespaces=fixtureNamespaces(input.dataNamespaces??{}),entry=nameOf(path);
        const key=JSON.stringify([entry,Object.entries(namespaces).sort(([a],[b])=>a.localeCompare(b))]);
        let child=contexts.get(key);
        if(!child){
          child={entry,namespaces,entered:new Set(),host:new Set(),owned:new Set(),projects:new Set(),data:new Set()};
          contexts.set(key,child);
        }
        visit(child,path,true,true,host);
        for(const directory of Object.keys(namespaces))if(!child.data.has(directory))
          throw Error('fixture data namespace is not a declared data input: '+directory+' ('+entry+')');
        return;
      }
      if(kind==='project-config'||kind==='generated-project'){
        const entry=nameOf(path);
        const role=projectRole(input.role);
        const key=JSON.stringify([kind,entry,input.directory,input.include,role]);
        if(context.projects.has(key))return;
        context.projects.add(key);
        const request=projectRequestFor(reader,path,input,file=>optionalPresence(context,reader,file));
        if(kind!=='generated-project'||request.kind==='generated')visit(context,path,false,true,false);
        const executable=role==='compiled-program';
        const project=projectRead(request,{entry:context.entry,dataNamespaces:context.namespaces},executable,checkedProject(reader,executable));
        for(const path of projectCapture(context,reader).merge(project.readerInputs))if(inside(root,path))visit(context,path,false,false,false);
        for(const match of project.matches)projectMatches.push({...structuredClone(match),reader,context:{entry:context.entry,dataNamespaces:structuredClone(context.namespaces)}});
        // Selection forces the reader's steps; a materializing consumer refuses
        // before any source-parent check; an unasked graph keeps its reads.
        if(project.installationReach&&options.unavailableInputs){
          const reached=project.installationReach,rows=reached.packages.map(row=>({kind:'installed-package-reach' as const,reader,
            context:{entry:context.entry,dataNamespaces:{...context.namespaces}},project:request.path,package:row.package,reason:reached.reason}));
          if(options.unavailableInputs==='refuse')throw new InstalledPackageReachUnavailable(rows);
          unavailableInputs.push(...rows);
        }
        for(const fact of project.dependencyObservations)projectCapture(context,reader).retain({
          observation:fact.observation,dependency:fact.dependency,causes:[{kind:fact.observation.kind,path:fact.observation.path}]});
        for(const fact of project.pinInputs){
          if(fact.observation.kind==='file'&&fact.observation.value!==null)visit(context,fact.observation.path,false,false,false,true);
          projectCapture(context,reader).retain({...fact,selectorOnly:true});
        }
        for(const fact of project.hostObservations)projectCapture(context,reader).retain({
          observation:fact.observation,environment:fact.environment,causes:[{kind:fact.observation.kind,path:fact.observation.path}]});
        for(const fact of project.installedObservations)projectCapture(context,reader).retain({
          observation:fact.observation,capability:fact.capability,causes:[{kind:fact.observation.kind,path:fact.observation.path}]});
        for(const fact of project.generatedObservations)projectCapture(context,reader).retain({
          observation:fact.observation,capability:fact.capability,causes:[{kind:fact.observation.kind,path:fact.observation.path}]});
        for(const config of project.configs)visit(context,resolve(root,config),false);
        // A compiler project has its own resolution and visit state. Literal
        // host imports and another project's options cannot replace its edges.
        const compiled:Context={entry:context.entry,namespaces:context.namespaces,entered:new Set(),host:new Set(),owned:new Set(),projects:context.projects,data:context.data,
          projectRole:role,compiledImports:new Map(project.modules.map(row=>[row.path,row.imports]))};
        // A declared read has no Program edges: its roots are placed, not entered.
        for(const entry of new Set([...project.roots,...project.modules.map(row=>row.path)]))visit(compiled,resolve(root,entry),!project.declared,true,false);

        return;
      }
      if (!lstatSync(path).isDirectory()) {
        if(kind==='data'||kind==='inspection')throw Error('declared '+kind+' input is not a directory: '+nameOf(path));
        if(kind==='members')throw Error('declared module members input is not a directory: '+nameOf(path));
        if(kind==='file'){
          reportByteInput?.({reader,path:nameOf(path)});
          observeFileLink(context,reader,path);
        }
        visit(context,path,kind!=='file',true,host);return;
      }
      if(kind==='file')throw Error('declared file input is not a file: '+nameOf(path));
      if (!inside(root, realpathSync(path))) throw new Error("asset is not an owned directory: " + path);
      const member=kind==='members'?moduleMemberName(input.member):undefined;
      const directory=nameOf(path);
      // One descriptor may retain a reader's existing metadata/data population
      // while entering only its named executable members. Private data grants
      // never remove the immutable member modules visited below.
      if(kind==='members'&&input.data)asset(context,reader,path,{path:input.path,kind:'data'},host);
      if(kind==='data')context.data.add(directory);
      const grant=kind==='data'?Object.keys(context.namespaces).find(name=>directory===name||directory.startsWith(name+'/')):undefined;
      const members=grant?[]:membersOf(directory,member);
      const row:DirectoryDeclaration={reader,directory,files:[...members],kind:kind==='members'?'module':kind,
        ...(member?{member}:{}),
        ...(grant?{fixture:{entry:context.entry,owner:context.namespaces[grant]!}}:{})};
      directories.push(row);reportDirectory?.(row);
      if(grant)return;
      for(const file of members){
        if(kind==='data'){files.add(file);runtimeFiles.add(file);placing.add(file);staging.add(file);}
        else visit(context,resolve(root,file),kind!=='inspection',kind!=='inspection',host);
      }
    }
    function visit(context:Context,path:string,enter=true,place=true,host=enter,compileOnly=false,stage=true,select=true):void {
      if (!inside(root, path)) throw new Error("module escapes source root: " + path);
      const name=nameOf(path);if(!compileOnly)runtimeFiles.add(name);if(stage){staging.add(name);owned.add(name);}if(select)files.add(name);
      if(enter?context.entered.has(name)&&(!host||context.host.has(name)):context.owned.has(name)){if(place)placing.add(name);return;}
      if(!ownedSources.has(path)){
        if (!lstatSync(path).isFile() || !inside(root, realpathSync(path))) throw new Error("module is not an owned source file: " + name);
        ownedSources.add(path);
      }
      context.owned.add(name);if(place)placing.add(name);
      if(!enter)return;
      context.entered.add(name);moduleFiles.add(name);
      if(host){
        context.host.add(name);hostFiles.add(name);
        if(options.nodeMajor!==undefined&&executableModuleSource(path)&&! /\.d\.[cm]?ts$/.test(path)){
          const filesystem=new OracleFilesystem(),physical=filesystem.realpath(path);
          for(const route of new Set([path,physical]))for(const candidate of oracleNodePackageScopes(route)){
            const bytes=filesystem.readBytes(candidate);
            if(bytes!==null){
              if(inside(root,candidate))visit(context,candidate,false,false,false);
              break;
            }
          }
          observe(context,name,'node26',filesystem.captured());
        }
      }
      // Aggregate ownership never suppresses another namespace context. A
      // later production import must still restore its real data membership.
      if(!executableModuleSource(path)&&!options.declarations?.has(name))return;
      if(context.localTypes){
        const imports=localImports(path);
        for(const specifier of imports){
          if(!/^\.\.?\//.test(specifier)||specifier.includes('\\'))throw Error('local type reference must name a relative source file: '+name+': '+specifier);
          const target=fileURLToPath(new URL(specifier,pathToFileURL(path)));
          if(nameOf(target).split('/').includes('node_modules'))throw Error('local type input enters an installed package: '+name+' -> '+specifier);
          visit(context,target,true,true,false,true);
        }
        return;
      }
      if(context.projectRole==='type-check')return;
      for(const target of buildModules?.imports.get(name)??[])visit(context,resolve(root,target),true,true,false,true);
      const {imports,assets}=parsed(path);
      const compiled=context.compiledImports?.get(name);
      if(compiled)for(const target of compiled)visit(context,resolve(root,target),true,true,false);
      else for(const specifier of imports)visit(context,fileURLToPath(new URL(specifier,pathToFileURL(path))),true,true,(host||buildModules?.files.has(name)===true)&&hostImports.get(path)!.has(specifier));
      for(const input of assets)asset(context,name,fileURLToPath(new URL(input.path,pathToFileURL(path))),input,host);
    }
    const production:Context={entry:'<entry>',namespaces:{},entered:new Set(),host:new Set(),owned:new Set(),projects:new Set(),data:new Set()};
    for(const entry of entries){
      if(typeof entry!=='string'){
        asset(production,'<entry>',fileURLToPath(entry.url),{path:entry.url.href,kind:entry.kind,
          ...('role' in entry?{role:entry.role}:{}),
          ...(entry.kind==='fixture'?{dataNamespaces:entry.dataNamespaces}:entry.kind==='members'?{member:entry.member,...(entry.data?{data:true}:{})}:entry.kind==='project-choice'?{alternatives:[...entry.alternatives]}:entry.kind==='project-catalogue'?{directory:entry.directory}:entry.kind==='project-members'?{prefix:entry.prefix,...projectMemberOptions(Object.keys(entry).some(key=>['optional','member','defaultConfig','include'].includes(key))?Object.fromEntries(Object.entries(entry).filter(([key])=>['optional','member','defaultConfig','include'].includes(key))):undefined)}:entry.kind==='generated-project'?{directory:entry.directory,include:entry.include}:entry.kind==='directory-candidates'?{candidates:entry.candidates}:{})});
        continue;
      }
      if(isAbsolute(entry))throw Error('module entry must be repository-relative: '+entry);
      const path=resolve(root,entry);
      if(lstatSync(path).isDirectory())asset(production,'<entry>',path,{path:entry,kind:'module'});
      else visit(production,path,true,true,!buildModules?.files.has(nameOf(path)),buildModules?.files.has(nameOf(path))??false);
    }
    if(options.localTypeEntries?.length){
      const types:Context={entry:'<entry>',namespaces:{},entered:new Set(),host:new Set(),owned:new Set(),projects:new Set(),data:new Set(),localTypes:true};
      for(const entry of options.localTypeEntries){
        if(isAbsolute(entry)||entry.split('/').includes('node_modules'))throw Error('local type entry must be a repository-local source: '+entry);
        visit(types,resolve(root,entry),true,true,false,true);
      }
    }
    for(const [,owner]of [...programCaptures].sort(([a],[b])=>a<b?-1:a>b?1:0))for(const captured of owner.capture.finish())
      observations.push({reader:owner.reader,context:owner.context,protocol:'project',...captured});
    projectMatches.sort((a,b)=>{const x=JSON.stringify([a.reader,a.context,a.request]),y=JSON.stringify([b.reader,b.context,b.request]);return x<y?-1:x>y?1:0;});
    return {files:[...files].sort(),runtimeFiles:[...runtimeFiles].sort(),ownedFiles:[...owned].sort(),moduleFiles:[...moduleFiles].sort(),hostFiles:[...hostFiles].sort(),placingFiles:[...placing].sort(),stagingFiles:[...staging].sort(),directories,optionalFiles,memberships,observations,projectMatches,...(unavailableInputs.length?{unavailableInputs}:{})};
  }
  /** A batch is one transaction, not a graph-lifetime result cache. Compiler
   * requests include their complete recipe and namespace context. Each first
   * request gets a fresh Program/filesystem; duplicate requests share only its
   * detached primitive answers. Validation finishes before the scope returns. */
  function withDescriptions<T>(body:(scoped:typeof describe)=>T):T{
    if(closed)throw Error('module graph is closed');
    if(batching)throw Error('module graph already has an active batch');
    batching=true;
    // Parser references are an intra-walk optimization too. Another explicit
    // batch must parse changed modules and enumerate its current tracked set.
    references.clear();sourceInputs.clear();sourceTexts.clear();ownedSources.clear();hostImports.clear();localTypeImports.clear();
    tracked=undefined;directoryFiles.clear();memberFiles.clear();statusPopulations.clear();presences.clear();metadataIndex=undefined;
    const discoveries=new Map<string,ProjectInputs>();
    const batchRead:ProjectRead=(request,context,compiled,checked)=>{
      if(options.projectInputs)return options.projectInputs.read(projectQuestion(request,compiled,checked),()=>readProject(request,context,compiled,checked));
      const key=JSON.stringify([request,context.entry,Object.entries(context.dataNamespaces).sort(([a],[b])=>a.localeCompare(b)),compiled,checked]);
      let result=discoveries.get(key);
      if(!result){result=readProject(request,context,compiled,checked);discoveries.set(key,result);}
      return result;
    };
    if(options.projectInputs?.parallel)batchRead.prepare=options.projectInputs.prepare;
    let active=true;
    const validation=readerBatchValidation(root);
    const optionalFiles=new Map<string,boolean>(),memberships=new Map<string,MembershipDeclaration['entries']>();
    const scoped:typeof describe=(entries,reportDirectory=options.directory,reportByteInput=options.byteInput,buildModules)=>{
      if(!active)throw Error('module graph description scope is closed');
      const snapshot=describeUsing(entries,reportDirectory,reportByteInput,buildModules,batchRead);
      // Consumers can project and release this complete snapshot immediately.
      // The fence owns only distinct replay answers, never its target payload.
      validation.add(snapshot);
      for(const row of snapshot.optionalFiles){
        if(optionalFiles.has(row.path)&&optionalFiles.get(row.path)!==row.present)
          throw Error('reader batch optional file changed: '+row.path);
        optionalFiles.set(row.path,row.present);
      }
      for(const row of snapshot.memberships){
        const previous=memberships.get(row.directory);
        if(previous&&JSON.stringify(previous)!==JSON.stringify(row.entries))throw Error('reader batch membership changed: '+row.directory);
        if(!previous)memberships.set(row.directory,row.entries.map(entry=>({...entry})));
      }
      return snapshot;
    };
    try{
      const result=body(scoped);
      active=false; // The body has ended, even while inspecting a then getter.
      if(result!==null&&(typeof result==='object'||typeof result==='function')&&'then' in result&&typeof result.then==='function')
        throw Error('module graph description scope requires a synchronous body');
      const validate=()=>{
        validation.validate();
        for(const [name,present]of optionalFiles){
          const path=resolve(root,name);metadataParents(root,path,'reader batch optional file');
          let stat:ReturnType<typeof lstatSync>|undefined;
          try{stat=lstatSync(path);}catch(error){if((error as NodeJS.ErrnoException).code!=='ENOENT')throw error;}
          if(stat&&(!stat.isFile()||stat.isSymbolicLink())||!!stat!==present)throw Error('reader batch optional file changed: '+name);
        }
        for(const [directory,entries]of memberships){
          const path=resolve(root,directory);metadataParents(root,path,'reader batch membership');
          const stat=lstatSync(path);
          if(!stat.isDirectory()||stat.isSymbolicLink()||JSON.stringify(directoryEntries(path))!==JSON.stringify(entries))
            throw Error('reader batch membership changed: '+directory);
        }
        for(const [path,sha256]of sourceInputs)if(createHash('sha256').update(readFileSync(resolve(root,path))).digest('hex')!==sha256)
          throw Error('reader batch source changed after parse: '+path);
        for(const path of ownedSources)if(!lstatSync(path).isFile()||!inside(root,realpathSync(path)))throw Error('reader batch source ownership changed: '+nameInRoot(path));
        if(tracked&&JSON.stringify(sourceFiles())!==JSON.stringify(execFileSync('git',gitArguments(['ls-files','-z','--cached']),{cwd:root,encoding:'utf8',maxBuffer:64<<20}).split('\0').filter(Boolean)))
          throw Error('reader batch tracked population changed during discovery');
      };
      validate();
      return result;
    }finally{active=false;validation.close();optionalFiles.clear();memberships.clear();discoveries.clear();statusPopulations.clear();presences.clear();batching=false;}
  }
  function describeBatch(requests:readonly ModuleDescriptionRequest[]):ModuleDescription[]{
    return mapDescriptions(requests,description=>description);
  }
  /** Project inside the transaction, retaining only the callback's result.
   * No result returns to the caller until every captured answer is replayed. */
  function mapDescriptions<T>(requests:readonly ModuleDescriptionRequest[],project:(description:ModuleDescription,index:number)=>T):T[]{
    return withDescriptions(describe=>requests.map((request,index)=>{
      const byteInputs:ByteInputDeclaration[]=[];
      const snapshot=describe(request.entries,()=>{},row=>byteInputs.push({...row}),request.buildModules);
      const result=project({snapshot,byteInputs},index);
      if(result!==null&&(typeof result==='object'||typeof result==='function')&&'then' in result&&typeof result.then==='function')
        throw Error('module graph projection requires a synchronous callback');
      return result;
    }));
  }
  const nameInRoot=(path:string)=>relative(root,path).split(sep).join('/');
  return {describe,describeBatch,mapDescriptions,withDescriptions,closure:(entries:readonly InputEntry[],reportDirectory?:ModuleClosureOptions['directory'])=>describe(entries,reportDirectory??options.directory).files,
    sourceInputs:()=>{if(closed)throw Error('module graph is closed');return [...sourceInputs].map(([path,sha256])=>({path,sha256}));},
    membershipIndex:()=>{if(closed)throw Error('module graph is closed');return metadataIndex??=membershipIndex(sourceFiles());},close:()=>{
      if(batching)throw Error('module graph cannot close an active batch');
      if(closed)return;closed=true;
      closeModuleGraphOwners([projects&&{name:'project API',close:()=>projects!.close()},api&&{name:'parser API',close:()=>api!.close()}]);
    }};
}

/** A public walk always gets a fresh graph, including fresh source bytes. */
export function moduleClosure(entries: readonly InputEntry[], options: ModuleClosureOptions = {}): string[] {
  const graph = moduleGraph(options);
  try {return graph.closure(entries);} finally {graph.close();}
}
