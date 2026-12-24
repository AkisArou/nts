// The settle warmups of JIT count cells (#1740): the warmup and repetitions a
// cell's last confirmed count took, keyed on the complete identity of what
// that count ran. A count with a recorded settle point counts once there and
// keeps the full settle judgment (count-driver.ts, netCount); one without
// runs the full confirmation and writes its point to the count's own store.
// The committed table is written only by this module's --record, from a
// store; a count never rewrites or deletes it. Each row names the commit its
// point was counted at, which --record keeps reachable (refs/cited/<sha>).
import {spawnSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {existsSync,lstatSync,readdirSync,readFileSync,readlinkSync,realpathSync,statSync} from 'node:fs';
import {hostname} from 'node:os';
import {delimiter,isAbsolute,join,relative,resolve,sep} from 'node:path';
import {fileURLToPath} from 'node:url';
import {durableRecord} from '../gate/durable-record.ts';
import {gitArguments} from '../gate/git-arguments/main.ts';
import {optionalFile} from '../gate/reader-inputs/main.ts';
import {runAsCommand} from '../differential/command-entry/main.ts';
import {hostObservations,type HostObservations} from '../gate/host-observations.ts';

/**
 * The committed table of settle warmups, one row per (row, column). It is
 * absent while a count-driver.ts edit's warmups are settled again, and a
 * count then finds no recorded point.
 */
export const SETTLE_RECORD=fileURLToPath(optionalFile(new URL('../../results/benchmarks/count-settle-warmups.json',import.meta.url)));
/**
 * The count instrument whose settle points these are: count-driver.ts's own
 * bytes. Any edit to it (its windows, settle rules, cap, horizon, hash key or
 * counted environment) leaves every recorded point stale, with no version to
 * bump by hand.
 */
export const SETTLE_PROTOCOL=new URL('./count-driver.ts',import.meta.url);
/** The environment variable that hands a count driver process its SettleSpec (JSON). */
export const SETTLE_SPEC_VARIABLE='NTS_BENCH_COUNT_SETTLE';
/**
 * What a JIT count cell declares about itself. `files` are the paths whose
 * bytes the counted process reads beyond its program (the row's comparator
 * workspace, its class directories, the JDK's runtime): each is hashed, a
 * directory as its whole tree. `paths` are only abstracted (the checkout, the
 * build directory). Every declared path is replaced by its name wherever it
 * occurs, in the arguments and in every hashed byte, so the same content in
 * another tree or build directory has the same identity. `store` is the
 * count's own folder of settle points, under its build directory. `counted_at` is
 * the commit the count is of, or why it has none (run-session.ts
 * countedAt): provenance, never identity.
 */
export type SettleSpec={store:string;row:string;column:string;files:Record<string,string>;paths:Record<string,string>;counted_at:CountedAt};
/** The commit a count ran at, with nts-bench built from its sources, or why it ran at none. */
export type CountedAt={commit:string}|{commit:null;why:string};
/**
 * A JIT cell's settle point: the warmup and repetitions its confirmed count
 * took, that count's operation, and whether it was accepted at its reach
 * short of the horizon (count-driver.ts, ReachLimited), which a count at the
 * point marks again.
 */
export type Settled={warmup:number;reps:number;per_operation_instructions:number;reach_limited:boolean};
/** The identity's parts, each a digest or an abstracted text: what changed when a point goes stale. */
export type IdentityParts={protocol:string;row:string;column:string;cpu:string;program:string;argv:string[];cwd:string;files:Record<string,string>;
  libraries:Record<string,string>};
export type SettleIdentity={identity:string;parts:IdentityParts};
/**
 * One store file: a settle point, the identity it was confirmed for, and the
 * commit its count ran at. Version 2 added counted_at; a version 1 store
 * predates it and is refused by name, never read as a malformed point.
 */
export const STORE_VERSION=2;
export type StoredSettle=Settled&{version:typeof STORE_VERSION;identity:string;parts:IdentityParts;row:string;column:string;measured_at:string;counted_at:CountedAt};
/** One committed row. */
export type SettleRow=Settled&{row:string;column:string;identity:string;commit:string;measured_at:string};
export type SettleTable={version:1;protocol:string;provenance:Record<string,unknown>;rows:SettleRow[]};

function fail(what:string):never{throw Error('count settle: '+what);}
const sha256=(bytes:Buffer|string)=>createHash('sha256').update(bytes).digest('hex');
const plain=(value:unknown):value is Record<string,unknown>=>value!==null&&typeof value==='object'&&!Array.isArray(value);
const name=(value:unknown,what:string)=>{if(typeof value!=='string'||!value.trim())fail(what+' is not a name');return value;};
const absolute=(value:unknown,what:string)=>{if(typeof value!=='string'||!isAbsolute(value))fail(what+' is not an absolute path');return value;};
const whole=(value:unknown,what:string)=>{if(typeof value!=='number'||!Number.isSafeInteger(value)||value<1)fail(what+' is not a positive whole number');return value;};
const finite=(value:unknown,what:string)=>{if(typeof value!=='number'||!Number.isFinite(value)||value<=0)fail(what+' is not a positive number');return value;};
const digest=(value:unknown,what:string)=>{if(typeof value!=='string'||!/^[a-f0-9]{64}$/.test(value))fail(what+' is not a SHA-256');return value;};
const commitOf=(value:unknown,what:string)=>{if(typeof value!=='string'||!/^[a-f0-9]{40}$/.test(value))fail(what+' is not a full commit SHA');return value;};
function countedAt(value:unknown,what:string):CountedAt{
  if(!plain(value))return fail(what+' is not an object');
  return value.commit===null?{commit:null,why:name(value.why,what+' reason')}:{commit:commitOf(value.commit,what+' commit')};
}
function paths(value:unknown,what:string):Record<string,string>{
  if(!plain(value))fail(what+' is not an object');
  return Object.fromEntries(Object.entries(value).map(([key,path])=>[name(key,what+' name'),absolute(path,`${what} ${key}`)]));
}

/** The variable that hands host columns the commit their count ran at (CountedAt, JSON), beside their store. */
export const COUNTED_AT_VARIABLE='NTS_BENCH_COUNT_COUNTED_AT';
/** A CountedAt from its JSON (COUNTED_AT_VARIABLE), validated whole. */
export function parseCountedAt(raw:string):CountedAt{return countedAt(JSON.parse(raw),'the count\'s counted_at');}
/** A SettleSpec from its JSON (SETTLE_SPEC_VARIABLE), validated whole. */
export function parseSettleSpec(raw:string):SettleSpec{
  const spec:unknown=JSON.parse(raw);
  if(!plain(spec))fail('spec is not an object');
  const files=paths(spec.files,'spec files'),abstracted=paths(spec.paths,'spec paths');
  for(const key of Object.keys(files))if(key in abstracted)fail(`spec names ${key} twice`);
  return {store:absolute(spec.store,'spec store'),row:name(spec.row,'spec row'),column:name(spec.column,'spec column'),files,paths:abstracted,
    counted_at:countedAt(spec.counted_at,'spec counted_at')};
}

/** Every declared path, and its real path where that differs, longest first, with the name that replaces it. */
function abstractions(spec:SettleSpec,cwd:string):[Buffer,string][]{
  const named=[...Object.entries(spec.files),...Object.entries(spec.paths)];
  const pairs=new Map<string,string>();
  for(const [key,path] of named){
    pairs.set(path,`<${key}>`);
    if(existsSync(path)){const real=realpathSync(path);if(!pairs.has(real))pairs.set(real,`<${key}>`);}
  }
  if(!pairs.has(cwd))pairs.set(cwd,'<cwd>');
  return [...pairs].sort((a,b)=>b[0].length-a[0].length).map(([path,label])=>[Buffer.from(path),label]);
}
function abstract(bytes:Buffer,named:[Buffer,string][]):Buffer{
  for(const [path,label] of named){
    if(bytes.indexOf(path)<0)continue;
    const parts:Buffer[]=[],replacement=Buffer.from(label);
    let from=0;
    for(let at=bytes.indexOf(path);at>=0;at=bytes.indexOf(path,from)){parts.push(bytes.subarray(from,at),replacement);from=at+path.length;}
    parts.push(bytes.subarray(from));bytes=Buffer.concat(parts);
  }
  return bytes;
}
const abstractText=(text:string,named:[Buffer,string][])=>abstract(Buffer.from(text),named).toString();
/** A path's content digest: a file's abstracted bytes, a directory's sorted tree, a link's abstracted target (never followed). */
function contentDigest(path:string,named:[Buffer,string][]):string{
  const stat=lstatSync(path);
  if(stat.isSymbolicLink())return sha256('link\0'+abstractText(readlinkSync(path),named));
  if(stat.isFile())return sha256(abstract(readFileSync(path),named));
  if(!stat.isDirectory())fail(path+' is neither a file, a directory nor a link');
  const lines:string[]=[];
  const walk=(directory:string)=>{
    for(const entry of readdirSync(directory).sort()){
      const full=join(directory,entry),kind=lstatSync(full);
      if(kind.isDirectory()){lines.push(relative(path,full)+'\0dir');walk(full);}
      else lines.push(relative(path,full)+'\0'+contentDigest(full,named));
    }
  };
  walk(path);
  return sha256('tree\0'+lines.join('\n'));
}
/** The program a command names, as the kernel would run it: an absolute path, or the first executable match on PATH. */
function resolveProgram(program:string,cwd:string,environment:NodeJS.ProcessEnv):string{
  if(program.includes('/'))return realpathSync(isAbsolute(program)?program:join(cwd,program));
  for(const directory of (environment.PATH??'').split(delimiter).filter(Boolean)){
    const candidate=join(directory,program);
    if(existsSync(candidate)&&statSync(candidate).isFile())return realpathSync(candidate);
  }
  return fail(`program ${program} is not on PATH`);
}
/**
 * The shared libraries the dynamic loader maps for an ELF file, from ldd: the
 * paths each needed library resolves to, and the loader itself. A file that
 * is not dynamic needs none. A library ldd cannot find alone is one the
 * process has already mapped when it loads the file (the JDK's own libraries
 * name libjvm.so, which the launcher loads first from the hashed JDK).
 */
function linkedLibraries(file:string,environment:NodeJS.ProcessEnv):string[]{
  const listed=spawnSync('ldd',[file],{encoding:'utf8',env:{PATH:environment.PATH??'/usr/bin',LC_ALL:'C'},timeout:60_000});
  if(listed.status!==0){
    if(/not a dynamic executable/.test(listed.stdout+listed.stderr))return [];
    return fail(`ldd ${file} failed: ${listed.error?.message??listed.stderr}`);
  }
  return listed.stdout.split('\n').flatMap(line=>{
    const target=/=>\s+(\/\S+)/.exec(line)?.[1]??/^\s*(\/\S+)\s+\(/.exec(line)?.[1];
    return target?[realpathSync(target)]:[];
  });
}
/** Every shared object file under a path, a file or a directory tree. */
function sharedObjects(path:string):string[]{
  const stat=lstatSync(path);
  if(stat.isFile())return /\.so(\.\d+)*$/.test(path)?[path]:[];
  if(!stat.isDirectory())return [];
  return readdirSync(path).sort().flatMap(entry=>sharedObjects(join(path,entry)));
}
/** What an identity observes of the host: the CPU's model, which decides the code a JIT generates and so how its work counts. */
export type SettleHost=Pick<HostObservations,'cpuModel'>;

/**
 * A JIT count cell's identity: one SHA-256 over the count instrument's bytes,
 * the row and column, the host CPU's model, the counted program's bytes, its
 * abstracted arguments and directory, each declared file's content, and the
 * shared libraries (the C library, the C++ runtime, the loader) that the
 * program and every declared shared object link.
 */
export function settleIdentity(spec:SettleSpec,program:string,args:readonly string[],cwd:string,environment:NodeJS.ProcessEnv,host:SettleHost,
  protocol:Buffer=readFileSync(SETTLE_PROTOCOL)):SettleIdentity{
  const named=abstractions(spec,cwd),resolved=resolveProgram(program,cwd,environment);
  // The libraries the program and every declared shared object link, outside
  // the declared files, which hash their own.
  const declared=Object.values(spec.files).map(path=>realpathSync(path));
  const inside=(file:string)=>declared.some(root=>file===root||file.startsWith(root+sep));
  const libraries=new Set<string>();
  for(const file of [resolved,...declared.flatMap(sharedObjects)])
    for(const library of linkedLibraries(file,environment))if(!inside(library))libraries.add(library);
  const parts:IdentityParts={protocol:sha256(protocol),row:spec.row,column:spec.column,cpu:host.cpuModel(),
    program:contentDigest(resolved,named),argv:args.map(arg=>abstractText(arg,named)),
    cwd:abstractText(cwd,named),
    files:Object.fromEntries(Object.entries(spec.files).sort(([a],[b])=>a<b?-1:1).map(([key,path])=>[key,contentDigest(path,named)])),
    libraries:Object.fromEntries([...libraries].sort().map(library=>[library,sha256(readFileSync(library))]))};
  return {identity:sha256(JSON.stringify(parts)),parts};
}

function settled(value:Record<string,unknown>,what:string):Settled{
  return {warmup:whole(value.warmup,what+' warmup'),reps:whole(value.reps,what+' repetitions'),
    per_operation_instructions:finite(value.per_operation_instructions,what+' operation'),
    reach_limited:typeof value.reach_limited==='boolean'?value.reach_limited:fail(what+' does not say whether it is reach-limited')};
}
function storedSettle(value:unknown,what:string):StoredSettle{
  if(plain(value)&&value.version===1)return fail(what+': count-settle store version 1 predates counted_at; re-settle or migrate');
  if(!plain(value)||value.version!==STORE_VERSION)return fail(`${what} is not a version ${STORE_VERSION} settle point`);
  const parts=value.parts;
  if(!plain(parts))return fail(what+' has no identity parts');
  const identity=digest(value.identity,what+' identity');
  if(sha256(JSON.stringify(parts))!==identity)fail(what+'\'s identity is not its parts\'');
  // The row and column a point is promoted under are its identity's own.
  const row=name(value.row,what+' row'),column=name(value.column,what+' column');
  if(row!==parts.row||column!==parts.column)fail(`${what} names ${row} ${column}, and its identity ${parts.row} ${parts.column}`);
  return {version:STORE_VERSION,identity,parts:parts as IdentityParts,row,column,measured_at:name(value.measured_at,what+' time'),
    counted_at:countedAt(value.counted_at,what+' counted_at'),...settled(value,what)};
}
export function readSettleTable(path=SETTLE_RECORD):SettleTable|undefined{
  if(!existsSync(path))return undefined;
  const table:unknown=JSON.parse(readFileSync(path,'utf8'));
  if(!plain(table)||table.version!==1||!Array.isArray(table.rows)||!plain(table.provenance))return fail(path+' is not a version 1 settle table');
  const rows=table.rows.map((row:unknown,index)=>{
    if(!plain(row))return fail(`${path} row ${index} is not an object`);
    return {row:name(row.row,`row ${index}`),column:name(row.column,`row ${index} column`),identity:digest(row.identity,`row ${index} identity`),
      commit:commitOf(row.commit,`row ${index} commit`),measured_at:name(row.measured_at,`row ${index} time`),...settled(row,`row ${index}`)};
  });
  return {version:1,protocol:digest(table.protocol,'table protocol'),provenance:table.provenance,rows};
}

const storeFile=(spec:SettleSpec,identity:string)=>join(spec.store,identity+'.json');
/** The settle point recorded for this identity: the count's own store first, then the committed table. */
export function recordedSettle(spec:SettleSpec,identity:string,table=SETTLE_RECORD):(Settled&{source:'store'|'table'})|undefined{
  const stored=storeFile(spec,identity);
  if(existsSync(stored)){
    const point=storedSettle(JSON.parse(readFileSync(stored,'utf8')),stored);
    if(point.identity!==identity)fail(stored+' names another identity');
    return {warmup:point.warmup,reps:point.reps,per_operation_instructions:point.per_operation_instructions,reach_limited:point.reach_limited,source:'store'};
  }
  const row=readSettleTable(table)?.rows.find(row=>row.identity===identity);
  return row&&{warmup:row.warmup,reps:row.reps,per_operation_instructions:row.per_operation_instructions,reach_limited:row.reach_limited,source:'table'};
}
/** Writes a confirmed settle point to the count's own store, never to the committed table. */
export function writeSettle(spec:SettleSpec,{identity,parts}:SettleIdentity,point:Settled,now=new Date()):void{
  const record:StoredSettle={version:STORE_VERSION,identity,parts,row:spec.row,column:spec.column,measured_at:now.toISOString(),counted_at:spec.counted_at,...point};
  storedSettle(record,'the new settle point');
  durableRecord(storeFile(spec,identity),record);
}

/**
 * Promotes a store into the committed table. The newest point of each (row,
 * column) at the instrument's current protocol replaces that pair's row only
 * when it was measured later than the row; an older point leaves the row and
 * is named (`older`), whatever order stores are promoted in. Every other row
 * stays. A store keeps the points of every driver and every tree it was
 * counted with (a build directory's store outlives a count-driver.ts edit or
 * a commit): only the current protocol's points counted at a commit are
 * promoted, each row naming its own point's commit, and the others are named
 * and left. A store with none is refused rather than recorded stale or
 * unattributed. Each file is named for the identity it holds. The table's
 * provenance cites the store by path and content digest (`storeDigest`).
 */
type Committed=StoredSettle&{counted_at:{commit:string}};
/** An incoming point older than the row it would replace: the row stays. */
export type OlderPoint={row:string;column:string;incoming:string;kept:string};
export type Promotion={table:SettleTable;older:OlderPoint[]};
/** The digest of a store's files, by name and content, in name order. */
export function storeDigest(store:string):string{
  const files=readdirSync(store).filter(file=>file.endsWith('.json')).sort();
  return sha256(files.map(file=>`${file}\0${sha256(readFileSync(join(store,file)))}\n`).join(''));
}
/** The table a store's promotion onto `previous` makes, and the points it leaves; writes nothing. */
export function promotion(store:string,host:SettleHost,previous:SettleTable|undefined,protocol:Buffer=readFileSync(SETTLE_PROTOCOL),
  now=new Date(),machine=hostname()):Promotion{
  const current=sha256(protocol),path=resolve(store);
  const stored=readdirSync(path).filter(file=>file.endsWith('.json')).sort().map(file=>{
    const point=storedSettle(JSON.parse(readFileSync(join(path,file),'utf8')),join(path,file));
    if(file!==point.identity+'.json')fail(join(path,file)+' holds the point of another identity, '+point.identity);
    return point;
  });
  if(!stored.length)fail(path+' holds no settle points');
  const driven=stored.filter(point=>point.parts.protocol===current),stale=stored.length-driven.length;
  if(!driven.length)fail(`${path} holds no settle point from this count driver (${current}): its ${stale} are from another`);
  const points=driven.filter((point):point is Committed=>point.counted_at.commit!==null);
  const uncommitted=driven.flatMap(point=>point.counted_at.commit===null?[point]:[]);
  if(!points.length)fail(`${path} holds no settle point counted at a commit: ${uncommitted.length} from this driver were counted where `+
    (uncommitted[0]!.counted_at as {why:string}).why);
  const newest=new Map<string,Committed>();
  for(const point of points){
    const key=point.row+'\0'+point.column,seen=newest.get(key);
    if(!seen||seen.measured_at<point.measured_at)newest.set(key,point);
  }
  const rows=new Map((previous?.protocol===current?previous.rows:[]).map(row=>[row.row+'\0'+row.column,row]));
  const older:OlderPoint[]=[],applied:Committed[]=[];
  for(const [key,point] of newest){
    const row=rows.get(key);
    if(row&&row.measured_at>=point.measured_at){
      // The same point promoted again changes nothing and is not news.
      if(row.measured_at!==point.measured_at||row.identity!==point.identity)
        older.push({row:point.row,column:point.column,incoming:point.measured_at,kept:row.measured_at});
      continue;
    }
    applied.push(point);
    rows.set(key,{row:point.row,column:point.column,identity:point.identity,warmup:point.warmup,reps:point.reps,
      per_operation_instructions:point.per_operation_instructions,reach_limited:point.reach_limited,commit:point.counted_at.commit,measured_at:point.measured_at});
  }
  const commits=[...new Set(applied.map(point=>point.counted_at.commit))].sort();
  const table:SettleTable={version:1,protocol:current,
    provenance:{tool:'tooling/bench/count-settle.ts --record',recorded_at:now.toISOString(),commits,store:path,store_sha256:storeDigest(path),
      points:points.length,promoted:applied.length,older:older.length,other_drivers:stale,uncommitted:uncommitted.length,host:machine,cpu_model:host.cpuModel()},
    rows:[...rows.values()].sort((a,b)=>a.row<b.row?-1:a.row>b.row?1:a.column<b.column?-1:a.column>b.column?1:0)};
  return {table,older};
}
/**
 * Records a store's promotion: every commit the new table's rows name is
 * cited (`cite`, citeCommits in the command) before the table is published,
 * and the table replaces `output` atomically. A refused citation leaves the
 * previous table as it was.
 */
export function promote(store:string,host:SettleHost,output:string,cite:(commits:string[])=>void,protocol:Buffer=readFileSync(SETTLE_PROTOCOL),
  now=new Date()):Promotion{
  const result=promotion(store,host,readSettleTable(output),protocol,now);
  cite(result.table.rows.map(row=>row.commit));
  durableRecord(output,result.table);
  return result;
}
/**
 * Whether the table at `output` is exactly what its cited store promotes to
 * alone, at the provenance it records: the store's digest, the recording
 * time, host and CPU model. A table that kept rows of an earlier one is not
 * reproducible from one store, and says so.
 */
export function checkTable(store:string,output=SETTLE_RECORD,protocol:Buffer=readFileSync(SETTLE_PROTOCOL)):void{
  const recorded=readSettleTable(output);
  if(!recorded)return fail(output+' holds no settle table');
  const provenance=recorded.provenance,path=resolve(store);
  if(provenance.store!==path)fail(`${output} cites the store ${String(provenance.store)}, not ${path}`);
  const digest=storeDigest(path);
  if(provenance.store_sha256!==digest)fail(`${path} is not the store ${output} cites: its digest is ${digest}, the table's ${String(provenance.store_sha256)}`);
  const cpu=name(provenance.cpu_model,'the table\'s cpu_model'),machine=name(provenance.host,'the table\'s host');
  const at=new Date(name(provenance.recorded_at,'the table\'s recorded_at'));
  const {table}=promotion(path,{cpuModel:()=>cpu},undefined,protocol,at,machine);
  if(JSON.stringify(table,null,2)+'\n'!==readFileSync(output,'utf8'))fail(`${path} does not reproduce ${output}: the table kept rows or provenance the store alone does not make`);
}

const SOURCE=fileURLToPath(new URL('../..',import.meta.url));
/**
 * Keeps every commit a table's rows name reachable after its branch goes:
 * refs/cited/<sha>, a pointer at that commit alone (docs/workflow.md), made
 * where missing. Returns the commits, each once.
 */
export function citeCommits(root:string,commits:readonly string[],env?:NodeJS.ProcessEnv):string[]{
  const unique=[...new Set(commits)].sort();
  const git=(args:string[])=>spawnSync('git',gitArguments(args),{cwd:root,encoding:'utf8',env});
  for(const commit of unique){
    commitOf(commit,'a cited commit');
    if(git(['cat-file','-e',commit+'^{commit}']).status!==0)fail(`the table cites ${commit}, which this repository does not hold`);
    const made=git(['update-ref',`refs/cited/${commit}`,commit,'']);
    if(made.status!==0&&git(['rev-parse','--verify','--quiet',`refs/cited/${commit}`]).stdout.trim()!==commit)
      fail(`refs/cited/${commit} cannot be made: ${made.stderr.trim()}`);
  }
  return unique;
}

runAsCommand(import.meta.url,()=>{
  try{
    const values=new Map<string,string>();let mode:'--record'|'--check'|undefined;
    const args=process.argv.slice(2);
    for(let at=0;at<args.length;at++){
      const flag=args[at]!;
      if(flag==='--record'||flag==='--check'){if(mode)fail('one of --record or --check');mode=flag;continue;}
      if(!['--from','--out'].includes(flag))fail('unknown argument '+flag);
      if(values.has(flag))fail('duplicate '+flag);
      const value=args[++at];if(!value||value.startsWith('--'))fail(flag+' needs a value');values.set(flag,value);
    }
    if(!mode||!values.has('--from'))fail('usage: count-settle.ts --record|--check --from <store> [--out <json>]');
    const store=values.get('--from')!,output=values.get('--out')??SETTLE_RECORD;
    if(mode==='--check'){checkTable(store,output);console.log(`count settle: ${store} reproduces ${output}`);return 0;}
    let cited:string[]=[];
    const {table,older}=promote(store,hostObservations(),output,commits=>{cited=citeCommits(SOURCE,commits);});
    for(const point of older)console.log(`count settle: kept ${point.row} ${point.column}, measured ${point.kept}; the store's point from ${point.incoming} is older`);
    console.log(`count settle: ${table.provenance.promoted} points promoted, ${older.length} older than their rows, ${table.provenance.other_drivers} from other drivers and `+
      `${table.provenance.uncommitted} counted at no commit left; ${table.rows.length} rows written to ${output}; cited ${cited.join(', ')}`);
    return 0;
  }catch(error){console.error(String(error));return 2;}
});
