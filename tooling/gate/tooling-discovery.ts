import {gitArguments} from "./git-arguments/main.ts";
// Discover test entries, rather than maintaining a second catalogue of folders.
import {execFileSync} from "node:child_process";
import {createRequire} from "node:module";
import {readdirSync,readFileSync} from "node:fs";
import {dirname,join,relative,resolve} from "node:path";
import {fileURLToPath,pathToFileURL} from "node:url";
import {publishToolingFailure,ToolingInstrumentError} from "./step-result.ts";
import {inspectSourceBatches,type SourceInput} from "./source-facts.ts";

const SOURCE=fileURLToPath(new URL('../..',import.meta.url));
export const TOOLING_TEST_EXCLUSIONS=relative(SOURCE,fileURLToPath(new URL('./tooling-test-exclusions.json',import.meta.url)));
export type ToolingTestExclusion={path:string;reason:string;step:string};
// Test entries that consume the gate compiler. The discovery audit below
// checks ambient reads against this declaration. Fixture-owned NTS_BIN
// assignments and reads in generated subprocess source do not use that pin.
export const COMPILER_TOOLING_TESTS: ReadonlySet<string> = new Set([
  "tooling/census/native-output.test.ts",
  "tooling/census/output-checkpoint.test.ts",
  "tooling/census/sampling-cli.test.ts",
  "tooling/census/test262-census.test.ts",
  "tooling/differential/program-oracles.test.ts",
  "tooling/gate/artifact-reuse.test.ts",
  "tooling/gate/benchmark-shadow.test.ts",
  "tooling/gate/dex-shadow.test.ts",
  "tooling/gate/oracle-entry-sessions.test.ts",
  "tooling/gate/step-result.test.ts",
  "tooling/gate/tooling-file-wiring.test.ts",
  "tooling/gate/unicode-census.test.ts",
  "tooling/gate/unicode-regexp-census.test.ts",
  "tooling/gate/unicode-version.test.ts",
  "tooling/gate/verifier-worker-infrastructure.test.ts",
]);
const COMPILER_ENV = new Set(["NTS_BIN", "NTS_SUITE_BIN", "NTS_TEST262_PROTOCOL"]);

export function toolingNeedsCompiler(files:readonly string[]|null,deferred:readonly string[]=[]):boolean {
  const skipped=new Set(deferred);
  return [...(files??COMPILER_TOOLING_TESTS)].some(path=>!skipped.has(path)&&COMPILER_TOOLING_TESTS.has(path));
}

export function validateToolingCompilerReads(inputs:Iterable<SourceInput>):void {
  const candidates=[...inputs].filter(({file,source})=>COMPILER_TOOLING_TESTS.has(file)||/NTS_BIN|NTS_SUITE_BIN|NTS_TEST262_PROTOCOL/.test(source));
  if(!candidates.length)return;
  const {API}=createRequire(import.meta.url)('typescript/sync') as typeof import('typescript/sync');
  const api=new API();
  try{
    inspectSourceBatches(api,candidates,facts=>{
      const {ast}=facts;
      const direct=facts.nodes.some(node=>{
        if(!ast.isPropertyAccessExpression(node)&&!ast.isElementAccessExpression(node))return false;
        const name=facts.name(node);
        if(!name.startsWith('process.env.')||!COMPILER_ENV.has(name.slice('process.env.'.length)))return false;
        const parent=facts.parents.get(node);
        return !parent||(!ast.isDeleteExpression(parent)&&!(ast.isBinaryExpression(parent)&&parent.left===node&&parent.operatorToken.kind===ast.SyntaxKind.EqualsToken));
      });
      const destructured=facts.variables.some(row=>row.initializer&&facts.name(row.initializer)==='process.env'&&ast.isObjectBindingPattern(row.name)
        &&row.name.elements.some(element=>{
          const key=element.propertyName??element.name;
          return key!==undefined&&COMPILER_ENV.has(facts.code(key).replace(/^['"]|['"]$/g,''));
        }));
      if((direct||destructured)!==COMPILER_TOOLING_TESTS.has(facts.file))throw new Error(`${facts.file}: ${direct||destructured?'reads the gate compiler without a tooling compiler prerequisite':'no longer reads the gate compiler'}; update tooling/gate/tooling-discovery.ts`);
    });
  }finally{api.close();}
}
export function isToolingTest(path:string):boolean {
  return /^tooling\/(?:[^/]+\/)*[^/]+\.test\.(?:ts|mjs)$/.test(path)
    &&!path.split("/").some(part=>["node_modules",".",".."].includes(part))&&!path.includes("\\");
}
function observe<T>(name:string,read:()=>T):T {
  try{return read();}
  catch(error){throw new ToolingInstrumentError("tooling-setup",`cannot observe ${name}: ${String(error)}`,{cause:error});}
}
export function toolingStepNames(root:string):string[] {
  return observe("gate step names",()=>execFileSync("sh",[join(root,relative(SOURCE,fileURLToPath(new URL('./all.sh',import.meta.url)))),"--list"],{
    cwd:root,encoding:"utf8",stdio:["ignore","pipe","pipe"],
  }).trim().split("\n").filter(Boolean));
}
export function parseToolingTestExclusions(value:unknown,steps:Iterable<string>):ToolingTestExclusion[] {
  if(!Array.isArray(value))throw new Error("tooling test exclusions must be an array");
  const owners=new Set(steps),seen=new Set<string>();
  return value.map((item:unknown)=>{
    if(typeof item!=="object"||item===null)throw new Error("invalid tooling test exclusion");
    const row=item as Record<string,unknown>;
    if(Object.keys(row).sort().join(",")!=="path,reason,step"||typeof row.path!=="string"||!isToolingTest(row.path)
      ||/[\x00-\x1f*?\[\]]/.test(row.path)||typeof row.reason!=="string"||!row.reason.trim()
      ||typeof row.step!=="string"||row.step==="tooling"||!owners.has(row.step))
      throw new Error(`invalid tooling test exclusion: ${JSON.stringify(item)}; requires an exact test path, reason and another existing gate step`);
    if(seen.has(row.path))throw new Error(`duplicate tooling test exclusion: ${row.path}`);
    seen.add(row.path);
    return {path:row.path,reason:row.reason,step:row.step};
  });
}
export function readToolingTestExclusions(root:string,steps:Iterable<string>):ToolingTestExclusion[] {
  const text=observe(TOOLING_TEST_EXCLUSIONS,()=>readFileSync(join(root,TOOLING_TEST_EXCLUSIONS),"utf8"));
  return parseToolingTestExclusions(JSON.parse(text),steps);
}
/** Shared with owed: an excluded test still owes the step that runs it. */
export function toolingTestStep(path:string,exclusions:readonly ToolingTestExclusion[]):string|undefined {
  return isToolingTest(path)?exclusions.find(row=>row.path===path)?.step??"tooling":undefined;
}
export function collectToolingTests(root:string):string[] {
  const files:string[]=[];
  function walk(path:string):void {
    const entries=observe(path,()=>readdirSync(join(root,path),{withFileTypes:true}));
    for(const entry of entries){
      if(entry.name==="node_modules")continue;
      const child=`${path}/${entry.name}`;
      if(entry.isDirectory())walk(child);
      else if(entry.isFile()&&isToolingTest(child)){
        // A landing passes its narrowed list one path per line.
        if(/[\r\n]/.test(child))throw new Error(`tooling test entry path holds a line break: ${JSON.stringify(child)}`);
        files.push(child);
      }
      else if(entry.isSymbolicLink()&&isToolingTest(child))throw new Error(`tooling test entry must be a regular file: ${child}`);
    }
  }
  walk("tooling");
  return files.sort();
}
/** Independent of the directory walker: dropping a folder must fail coverage.
 * Include untracked and ignored files too; node_modules is the only directory
 * exception, and neither an index omission nor .gitignore may hide a test. */
export function toolingTestInventory(root:string):string[] {
  const paths=observe("Git tooling test inventory",()=>execFileSync("git",gitArguments(["ls-files","-z","--cached","--others","--","tooling"]),{
    cwd:root,encoding:"utf8",maxBuffer:16*1024*1024,stdio:["ignore","pipe","pipe"],
  }));
  return [...new Set(paths.split("\0").filter(isToolingTest))].sort();
}
export function validateToolingCoverage(inventory:readonly string[],collected:readonly string[],exclusions:readonly ToolingTestExclusion[]):void {
  const expected=new Set(inventory),covered=new Set<string>();
  if(!expected.size)throw new Error("tooling test inventory is empty");
  for(const path of [...collected,...exclusions.map(row=>row.path)]){
    if(!expected.has(path))throw new Error(`stale or unknown tooling test entry: ${path}`);
    if(covered.has(path))throw new Error(`tooling test entry collected more than once or also excluded: ${path}`);
    covered.add(path);
  }
  const missing=[...expected].filter(path=>!covered.has(path));
  if(missing.length)throw new Error(`tooling tests neither collected nor explicitly excluded:\n${missing.join("\n")}`);
}
export function discoverToolingTests(root:string):{files:string[];exclusions:ToolingTestExclusion[];inventoryCount:number} {
  const inventory=toolingTestInventory(root),exclusions=readToolingTestExclusions(root,toolingStepNames(root));
  const excluded=new Set(exclusions.map(row=>row.path));
  const files=collectToolingTests(root).filter(path=>!excluded.has(path));
  validateToolingCoverage(inventory,files,exclusions);
  validateToolingCompilerReads(files.map(file=>({file,source:readFileSync(join(root,file),'utf8')})));
  return {files,exclusions,inventoryCount:inventory.length};
}
/** What a collection runs: every collected entry, or the listed ones. */
export type ToolingCollection={run:string[];deferred:string[];deleted:string[]};
/** The selector self-test entry, beside the collected test files. */
export const TOOLING_SELF_TEST_ENTRY='tooling/gate/owed.mjs';
/**
 * The entries a `--collect` run starts: the listed files when a landing lists
 * them, else every collected entry and the selector self-test, less the
 * deferred ones. A listed or deferred path must be a collected entry; one the
 * change deleted is reported, not run. Anything else is refused by name, so a
 * narrowed list can never name a file the step does not own.
 */
export function toolingCollection(selection:{files:readonly string[];exclusions:readonly ToolingTestExclusion[]},listed:readonly string[],deferred:readonly string[],exists:(path:string)=>boolean):ToolingCollection{
  const owned=new Set([...selection.files,TOOLING_SELF_TEST_ENTRY]),deleted=new Set<string>();
  const check=(path:string,role:string):boolean=>{
    if(owned.has(path))return true;
    const assigned=selection.exclusions.find(row=>row.path===path);
    if(assigned)throw new ToolingInstrumentError('tooling-setup',`${role} tooling entry ${path} belongs to step ${assigned.step}, not tooling`);
    if(exists(path))throw new ToolingInstrumentError('tooling-setup',`${role} path ${path} is not a collected tooling test entry`);
    deleted.add(path);return false;
  };
  const wanted=listed.length?[...new Set(listed)].filter(path=>check(path,'listed')):[...owned];
  const skip=new Set([...new Set(deferred)].filter(path=>check(path,'deferred')));
  return {run:wanted.filter(path=>!skip.has(path)).sort(),deferred:wanted.filter(path=>skip.has(path)).sort(),deleted:[...deleted].sort()};
}
/** `--collect [--defer <file>... --] [<file>...]`: the listed entries, or
 * every collected one, less the deferred. A landing's code sets the same two
 * lists in NTS_TOOLING_FILES and NTS_TOOLING_DEFERRED, one path per line. */
export function collectorArguments(args:readonly string[],env:NodeJS.ProcessEnv={}):{listed:string[];deferred:string[]}{
  const lines=(value:string|undefined)=>(value??'').split('\n').filter(Boolean);
  const deferred:string[]=lines(env.NTS_TOOLING_DEFERRED);let rest=[...args];
  if(rest[0]==='--defer'){
    const end=rest.indexOf('--');
    if(end<0)throw new ToolingInstrumentError('tooling-setup','the tooling collector\'s --defer list ends with --');
    deferred.push(...rest.slice(1,end));rest=rest.slice(end+1);
  }
  const option=rest.find(arg=>arg.startsWith('-'));
  if(option!==undefined)throw new ToolingInstrumentError('tooling-setup',`the tooling collector takes files, not ${option}`);
  return {listed:[...rest,...lines(env.NTS_TOOLING_FILES)],deferred};
}
/** Named wide owners run precisely the entries assigned by the same table
 * that removes them from ordinary tooling collection. */
export function toolingTestsForStep(root:string,step:string):string[]{
  const selection=discoverToolingTests(root);
  const files=selection.exclusions.filter(row=>toolingTestStep(row.path,selection.exclusions)===step).map(row=>row.path);
  if(!files.length)throw new ToolingInstrumentError('tooling-setup',`no tooling test entries are assigned to step ${JSON.stringify(step)}`);
  return files;
}
if(process.argv[1]&&pathToFileURL(resolve(process.argv[1])).href===import.meta.url){
  try {
    const mode=process.argv.slice(2);
    if(mode.length!==1||mode[0]!=="--list")throw new Error("usage: node tooling/gate/tooling-discovery.ts --list");
    const root=resolve(dirname(fileURLToPath(import.meta.url)),"../.."),selection=discoverToolingTests(root);
    process.stdout.write(JSON.stringify(selection,null,2)+"\n");
  } catch(error) {
    if(error instanceof ToolingInstrumentError)publishToolingFailure(error);
    process.stderr.write((error instanceof Error?error.stack:String(error))+"\n");
    process.exitCode=error instanceof ToolingInstrumentError?2:1;
  }
}
