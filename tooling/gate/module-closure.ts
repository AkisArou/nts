import {gitArguments} from "./git-arguments/main.ts";
// Module membership, read from each source tree's own declarations.
// Literal relative import() is followed like a static import; computed imports
// (variables or interpolated templates) must be named as another entry.
import {lstatSync, readFileSync, realpathSync} from "node:fs";
import {dirname,isAbsolute, join, relative, resolve, sep} from "node:path";
import {fileURLToPath, pathToFileURL} from "node:url";
import {createRequire} from "node:module";
import {execFileSync} from "node:child_process";
import {SourceFacts} from './source-facts.ts';
import {projectList} from './reader-inputs/main.ts';
import {captureToolchain,type Capture,type InstalledTypeScript} from '../differential/oracle-toolchain.ts';
import {projectInputOwner,type ProjectInputs} from './project-inputs.ts';
import type {ProjectMatch,ProjectRequest} from './project-discovery.ts';
import {projectRole,executableModuleSource,fixtureNamespaces,moduleMemberName,projectMemberPrefix,projectMemberOptions,relativeProjectInput,matchesModuleMember,directoryCandidates,type DataNamespaces,type DirectoryDeclaration,type ModuleDeclarations,type ReaderInput,type InputEntry,type OptionalFileDeclaration,type MembershipDeclaration,type ReaderContext,type ReaderProtocol} from './reader-inputs/main.ts';
import {directoryEntries,metadataParents} from './reader-metadata.ts';
import {OracleFilesystem} from '../differential/oracle-filesystem.ts';
import type {HostObservation} from '../differential/oracle-runtime.ts';
import {captureReaderObservations,projectObservationCapture} from './reader-observations.ts';
import type {ProjectEnvironmentAbsence} from './project-environment.ts';
import type {InstalledProjectDependency} from './project-dependencies.ts';
import {readDependencyCatalog,type DependencyCatalogTrust} from '../inputs/dependency-catalog.ts';
import {dependencySourceNames} from '../inputs/dependency-source-candidates.ts';
import {gitStatusInputPopulation,installationStatusCandidates} from '../inputs/dependency-input-names.ts';
import type {GeneratedProjectCapability} from './generated-project.ts';
export type {DirectoryDeclaration,ModuleDeclarations} from './reader-inputs/main.ts';
export type ReaderObservation={reader:string;context:ReaderContext;protocol:ReaderProtocol;observation:HostObservation;
  observationOnly?:true;
  environment?:ProjectEnvironmentAbsence;
  dependency?:InstalledProjectDependency;selectorOnly?:true;
  capability?:InstalledTypeScript|GeneratedProjectCapability;causes:{kind:HostObservation['kind'];path:string}[]};
/** The canonical graph owns derived facts; the declaration leaf has no parser
 * or oracle dependency in either import direction. */
/** An installed package a declared Program reaches while the installation
 * catalog that authenticates it is unavailable. */
export type InstalledPackageReach={kind:'installed-package-reach';reader:string;context:ReaderContext;project:string;package:string;reason:string};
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
/** Placement and fixture reproduction are independent of the files read. */
export type InputSnapshot={files:string[];ownedFiles:string[];moduleFiles:string[];placingFiles:string[];stagingFiles:string[];directories:DirectoryDeclaration[];
  optionalFiles:OptionalFileDeclaration[];memberships:MembershipDeclaration[];observations:ReaderObservation[];
  projectMatches:(ProjectMatch&{reader:string;context:ReaderContext})[]};

const SOURCE = fileURLToPath(new URL("../..", import.meta.url));
export type ModuleClosureOptions = {sourceRoot?: string;
  dependencyCatalog?:DependencyCatalogTrust|null;
  /** Fixture project roots whose local type source closure is reproduced in
   * addition to ordinary runtime inputs; never resolves installed packages. */
  localTypeEntries?:readonly string[];
  /** A consumer that materializes the closure refuses a declared Program whose
   * installed packages it cannot authenticate; any other graph keeps the reads. */
  unavailableInputs?:'refuse';
  generatedTemporaryParent?:string;
  /** A caller which already owns parsed source facts supplies detached edges. */
  declarations?:ReadonlyMap<string,ModuleDeclarations>;
  /** Place compiled-program projects from their configs, without building
   * their Programs; a read outside the corpus region is refused (corpus-region.ts). */
  declaredCorpus?:true};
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
  const references = new Map<string,ModuleDeclarations>();
  const sourceTexts=new Map<string,string>();
  // The same graph owns parsed source bytes and their source-file identity.
  // A later namespace reuses that identity without repeating realpath.
  // Captured protocol observations have their own fresh read/validation path.
  const ownedSources=new Set<string>();
  const localTypeImports=new Map<string,readonly string[]>();
  let tracked: string[] | undefined;
  // A graph owns one tracked inventory. Contexts select from that inventory;
  // they never need to rescan every tracked path for the same directory.
  const directoryFiles=new Map<string,string[]>(),memberFiles=new Map<string,Map<string,string[]>>();
  // One Git status population per exact path list over the tracked inventory.
  const statusPopulations=new Map<string,ReturnType<typeof gitStatusInputPopulation>>();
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
  let closed=false;
  const installed=()=>toolchain??=captureToolchain(resolve(require.resolve('typescript/package.json'),'..'));
  function parseSource<T>(path:string,read:(facts:SourceFacts)=>T):T{
    let source=sourceTexts.get(path);
    if(source===undefined){
      source=readFileSync(path,'utf8');sourceTexts.set(path,source);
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
    if(supplied){references.set(path,supplied);return supplied;}
    return parseSource(path,facts=>{
      const result=facts.moduleDeclarations();
      localTypeImports.set(path,facts.localTypeImports());
      references.set(path,result);return result;
    });
  }
  const readProject=(request:ProjectRequest,compiled:boolean):ProjectInputs=>
    (projects??=projectInputOwner(root,installed,options.generatedTemporaryParent,options.dependencyCatalog??null,options.declaredCorpus)).read([request],compiled);
  function describe(entries:readonly InputEntry[]):InputSnapshot {
    if(closed)throw Error('module graph is closed');
    const files=new Set<string>(),owned=new Set<string>(),moduleFiles=new Set<string>(),placing=new Set<string>(),staging=new Set<string>(),directories:DirectoryDeclaration[]=[];
    const optionalFiles:OptionalFileDeclaration[]=[],memberships:MembershipDeclaration[]=[];
    const observations:ReaderObservation[]=[];
    const projectMatches:InputSnapshot['projectMatches']=[];
    type Context={entry:string;namespaces:DataNamespaces;entered:Set<string>;owned:Set<string>;projects:Set<string>;data:Set<string>;
      localTypes?:true;projectRole?:import('./reader-inputs/main.ts').ProjectRole;compiledImports?:ReadonlyMap<string,readonly string[]>};
    const contexts=new Map<string,Context>();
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
        for(const path of projectCapture(context,reader).add(rows,matchingEntries))if(inside(root,path))visit(context,path,false,false);
        return;
      }
      for(const captured of captureReaderObservations(root,rows)){
        if(captured.observation.kind==='file'&&captured.observation.value!==null&&inside(root,captured.observation.path))
          visit(context,captured.observation.path,false,false);
        observations.push({reader,context:{entry:context.entry,dataNamespaces:context.namespaces},protocol,...captured});
      }
    };
    function presence(path:string,name:string):boolean{
      metadataParents(root,path,'optional file');
      let stat:ReturnType<typeof lstatSync>|undefined;
      try{stat=lstatSync(path);}catch(error){if((error as NodeJS.ErrnoException).code!=='ENOENT')throw error;}
      if(stat&&(!stat.isFile()||stat.isSymbolicLink()))throw Error('optional file input is not a regular file: '+name);
      return !!stat;
    }
    function optionalPresence(context:Context,reader:string,path:string,inspectionOnly=false,observationOnly=false):boolean{
      const name=nameOf(path),present=presence(path,name);
      optionalFiles.push({reader,path:name,present,context:{entry:context.entry,dataNamespaces:context.namespaces},...(inspectionOnly?{inspectionOnly:true as const}:{}),...(observationOnly?{observationOnly:true as const}:{})});
      if(present)visit(context,path,false,false,!inspectionOnly,!observationOnly);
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
    type PopulationMember={path:string;input:ReaderInput;required?:string};
    function projectPopulation(context:Context,reader:string,members:()=>Iterable<PopulationMember>):void{
      for(const {path,input,required}of members()){
        if(required&&!optionalPresence(context,reader,required))continue;
        asset(context,reader,path,input);
      }
    }
    function asset(context:Context,reader:string,path:string,input:ReaderInput):void {
      // Directory URLs may carry a trailing separator. These root descriptors
      // have one lexical representation before containment or equality checks.
      if(['installation-inputs','dependency-source-inputs','installation-status-inputs'].includes(input.kind))path=resolve(path);
      if (!inside(root, path)) throw new Error("asset escapes source root: " + path);
      const kind=input.kind;
      if(['project-config','project-members','generated-project'].includes(kind))projectRole(input.role);
      // Accepted main blobs have no candidate filesystem or staging role.
      if(kind==='accepted-revision')return;
      if(kind==='installation-inputs'||kind==='dependency-source-inputs'||kind==='installation-status-inputs'){
        if(path!==root)throw Error(kind+' must name the canonical source root: '+reader);
        const statusPopulation=(paths:readonly string[],observationOnly=false)=>{
          const key=JSON.stringify(paths);
          let population=statusPopulations.get(key);
          if(!population){population=gitStatusInputPopulation(paths,sourceFiles());statusPopulations.set(key,population);}
          for(const name of population.files)optionalPresence(context,reader,resolve(root,name),reader!=='<entry>',observationOnly);
          for(const name of population.controls)optionalPresence(context,reader,resolve(root,name),reader!=='<entry>',observationOnly);
          for(const directory of population.directories){
            const row:DirectoryDeclaration={reader,directory,kind:'inspection',files:population.files.filter(file=>file.startsWith(directory+'/')),context:{entry:context.entry,dataNamespaces:{...context.namespaces}}};
            directories.push(row);
          }
        };
        if(kind==='dependency-source-inputs'){
          // The graph's own tracked inventory: the same `ls-files --cached` population.
          statusPopulation(dependencySourceNames(sourceFiles()),true);
        }else if(kind==='installation-status-inputs'){
          statusPopulation(installationStatusCandidates(sourceFiles(),path=>readFileSync(resolve(root,path),'utf8')));
        }else{
          const installed=readDependencyCatalog(options.dependencyCatalog??null,root);
          if(installed.state!=='current')throw Error('installation input population is unavailable: '+installed.reason);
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
            else if(type==='file'){visit(context,target,false,false);members.push(nameOf(target));}
            else throw Error('conservative traversal refuses symbolic or unsupported input: '+nameOf(target));
          }
        };
        walk(path,true);observe(context,reader,'filesystem',filesystem.captured());
        const row:DirectoryDeclaration={reader,directory:nameOf(path),kind:'conservative',files:members.sort(),context:{entry:context.entry,dataNamespaces:{...context.namespaces}}};
        directories.push(row);return;
      }
      if(kind==='directory-candidates'){
        const candidates=directoryCandidates(pathToFileURL(path),input.candidates!).candidates;
        asset(context,reader,path,{kind:'membership',path:input.path});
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
          directories.push(row);return;
        }
        asset(context,reader,path,{kind:'membership',path:input.path});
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
      if(kind==='optional-file'){optionalPresence(context,reader,path);return;}
      if (kind === 'project-list') {
        visit(context, path, false);
        for (const config of projectList(pathToFileURL(path), projectRole(input.role))) {
          asset(context, reader, fileURLToPath(config.url), {path: config.url.href, kind: config.kind, role: config.role});
        }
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
          child={entry,namespaces,entered:new Set(),owned:new Set(),projects:new Set(),data:new Set()};
          contexts.set(key,child);
        }
        visit(child,path);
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
        if(kind!=='generated-project'||request.kind==='generated')visit(context,path,false);
        const executable=role==='compiled-program';
        const project=readProject(request,executable);
        for(const path of projectCapture(context,reader).merge(project.readerInputs))if(inside(root,path))visit(context,path,false,false);
        for(const match of project.matches)projectMatches.push({...structuredClone(match),reader,context:{entry:context.entry,dataNamespaces:structuredClone(context.namespaces)}});
        // A materializing consumer refuses before any source-parent check; an
        // unasked graph keeps its reads.
        if(project.installationReach&&options.unavailableInputs){
          const reached=project.installationReach;
          throw new InstalledPackageReachUnavailable(reached.packages.map(row=>({kind:'installed-package-reach' as const,reader,
            context:{entry:context.entry,dataNamespaces:{...context.namespaces}},project:request.path,package:row.package,reason:reached.reason})));
        }
        for(const fact of project.dependencyObservations)projectCapture(context,reader).retain({
          observation:fact.observation,dependency:fact.dependency,causes:[{kind:fact.observation.kind,path:fact.observation.path}]});
        for(const fact of project.pinInputs){
          if(fact.observation.kind==='file'&&fact.observation.value!==null)visit(context,fact.observation.path,false,false);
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
        const compiled:Context={entry:context.entry,namespaces:context.namespaces,entered:new Set(),owned:new Set(),projects:context.projects,data:context.data,
          projectRole:role,compiledImports:new Map(project.modules.map(row=>[row.path,row.imports]))};
        // A declared read has no Program edges: its roots are placed, not entered.
        for(const entry of new Set([...project.roots,...project.modules.map(row=>row.path)]))visit(compiled,resolve(root,entry),!project.declared);
        return;
      }
      if (!lstatSync(path).isDirectory()) {
        if(kind==='data'||kind==='inspection')throw Error('declared '+kind+' input is not a directory: '+nameOf(path));
        if(kind==='members')throw Error('declared module members input is not a directory: '+nameOf(path));
        visit(context,path,kind!=='file');return;
      }
      if(kind==='file')throw Error('declared file input is not a file: '+nameOf(path));
      if (!inside(root, realpathSync(path))) throw new Error("asset is not an owned directory: " + path);
      const member=kind==='members'?moduleMemberName(input.member):undefined;
      const directory=nameOf(path);
      // One descriptor may retain a reader's existing metadata/data population
      // while entering only its named executable members. Private data grants
      // never remove the immutable member modules visited below.
      if(kind==='members'&&input.data)asset(context,reader,path,{path:input.path,kind:'data'});
      if(kind==='data')context.data.add(directory);
      const grant=kind==='data'?Object.keys(context.namespaces).find(name=>directory===name||directory.startsWith(name+'/')):undefined;
      const members=grant?[]:membersOf(directory,member);
      const row:DirectoryDeclaration={reader,directory,files:[...members],kind:kind==='members'?'module':kind,
        ...(member?{member}:{}),
        ...(grant?{fixture:{entry:context.entry,owner:context.namespaces[grant]!}}:{})};
      directories.push(row);
      if(grant)return;
      for(const file of members){
        if(kind==='data'){files.add(file);placing.add(file);staging.add(file);}
        else visit(context,resolve(root,file),kind!=='inspection',kind!=='inspection');
      }
    }
    function visit(context:Context,path:string,enter=true,place=true,stage=true,select=true):void {
      if (!inside(root, path)) throw new Error("module escapes source root: " + path);
      const name=nameOf(path);if(stage){staging.add(name);owned.add(name);}if(select)files.add(name);
      if((enter?context.entered:context.owned).has(name)){if(place)placing.add(name);return;}
      if(!ownedSources.has(path)){
        if (!lstatSync(path).isFile() || !inside(root, realpathSync(path))) throw new Error("module is not an owned source file: " + name);
        ownedSources.add(path);
      }
      context.owned.add(name);if(place)placing.add(name);
      if(!enter)return;
      context.entered.add(name);moduleFiles.add(name);
      // Aggregate ownership never suppresses another namespace context. A
      // later production import must still restore its real data membership.
      if(!executableModuleSource(path)&&!options.declarations?.has(name))return;
      if(context.localTypes){
        const imports=localImports(path);
        for(const specifier of imports){
          if(!/^\.\.?\//.test(specifier)||specifier.includes('\\'))throw Error('local type reference must name a relative source file: '+name+': '+specifier);
          const target=fileURLToPath(new URL(specifier,pathToFileURL(path)));
          if(nameOf(target).split('/').includes('node_modules'))throw Error('local type input enters an installed package: '+name+' -> '+specifier);
          visit(context,target);
        }
        return;
      }
      if(context.projectRole==='type-check')return;
      const {imports,assets}=parsed(path);
      const compiled=context.compiledImports?.get(name);
      if(compiled)for(const target of compiled)visit(context,resolve(root,target));
      else for(const specifier of imports)visit(context,fileURLToPath(new URL(specifier,pathToFileURL(path))));
      for(const input of assets)asset(context,name,fileURLToPath(new URL(input.path,pathToFileURL(path))),input);
    }
    const production:Context={entry:'<entry>',namespaces:{},entered:new Set(),owned:new Set(),projects:new Set(),data:new Set()};
    for(const entry of entries){
      if(typeof entry!=='string'){
        asset(production,'<entry>',fileURLToPath(entry.url),{path:entry.url.href,kind:entry.kind,
          ...('role' in entry?{role:entry.role}:{}),
          ...(entry.kind==='fixture'?{dataNamespaces:entry.dataNamespaces}:entry.kind==='members'?{member:entry.member,...(entry.data?{data:true}:{})}:entry.kind==='project-members'?{prefix:entry.prefix,...projectMemberOptions(Object.keys(entry).some(key=>['optional','member','defaultConfig','include'].includes(key))?Object.fromEntries(Object.entries(entry).filter(([key])=>['optional','member','defaultConfig','include'].includes(key))):undefined)}:entry.kind==='directory-candidates'?{candidates:entry.candidates}:{})});
        continue;
      }
      if(isAbsolute(entry))throw Error('module entry must be repository-relative: '+entry);
      const path=resolve(root,entry);
      if(lstatSync(path).isDirectory())asset(production,'<entry>',path,{path:entry,kind:'module'});
      else visit(production,path);
    }
    if(options.localTypeEntries?.length){
      const types:Context={entry:'<entry>',namespaces:{},entered:new Set(),owned:new Set(),projects:new Set(),data:new Set(),localTypes:true};
      for(const entry of options.localTypeEntries){
        if(isAbsolute(entry)||entry.split('/').includes('node_modules'))throw Error('local type entry must be a repository-local source: '+entry);
        visit(types,resolve(root,entry));
      }
    }
    for(const [,owner]of [...programCaptures].sort(([a],[b])=>a<b?-1:a>b?1:0))for(const captured of owner.capture.finish())
      observations.push({reader:owner.reader,context:owner.context,protocol:'project',...captured});
    projectMatches.sort((a,b)=>{const x=JSON.stringify([a.reader,a.context,a.request]),y=JSON.stringify([b.reader,b.context,b.request]);return x<y?-1:x>y?1:0;});
    return {files:[...files].sort(),ownedFiles:[...owned].sort(),moduleFiles:[...moduleFiles].sort(),placingFiles:[...placing].sort(),stagingFiles:[...staging].sort(),directories,optionalFiles,memberships,observations,projectMatches};
  }
  return {describe,closure:(entries:readonly InputEntry[])=>describe(entries).files,
    close:()=>{
      if(closed)return;closed=true;
      closeModuleGraphOwners([projects&&{name:'project API',close:()=>projects!.close()},api&&{name:'parser API',close:()=>api!.close()}]);
    }};
}

/** A public walk always gets a fresh graph, including fresh source bytes. */
export function moduleClosure(entries: readonly InputEntry[], options: ModuleClosureOptions = {}): string[] {
  const graph = moduleGraph(options);
  try {return graph.closure(entries);} finally {graph.close();}
}
