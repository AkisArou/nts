import {gitArguments} from "./git-arguments/main.ts";
// Discover test entries, rather than maintaining a second catalogue of folders.
import {execFileSync} from "node:child_process";
import {createRequire} from "node:module";
import {readdirSync,readFileSync} from "node:fs";
import {dirname,join,resolve} from "node:path";
import {fileURLToPath,pathToFileURL} from "node:url";
import {publishToolingFailure,ToolingInstrumentError} from "./step-result.ts";
import {inspectSourceBatches,type SourceInput} from "./source-facts.ts";

// Test entries that consume the gate compiler. The discovery audit below
// checks ambient reads against this declaration. Fixture-owned NTS_BIN
// assignments and reads in generated subprocess source do not use that pin.
export const COMPILER_TOOLING_TESTS: ReadonlySet<string> = new Set([
  "tooling/census/native-output.test.ts",
  "tooling/census/output-checkpoint.test.ts",
  "tooling/census/sampling-cli.test.ts",
  "tooling/census/test262-census.test.ts",
  "tooling/differential/program-kept-answers.test.ts",
  "tooling/differential/program-oracles.test.ts",
  "tooling/gate/artifact-reuse.test.ts",
  "tooling/gate/oracle-entry-sessions.test.ts",
  "tooling/gate/step-result.test.ts",
  "tooling/gate/unicode-census.test.ts",
  "tooling/gate/unicode-regexp-census.test.ts",
  "tooling/gate/unicode-version.test.ts",
  "tooling/gate/verifier-worker-infrastructure.test.ts",
  "tooling/records/pending-outcome-cli.test.ts",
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
export function validateToolingCoverage(inventory:readonly string[],collected:readonly string[]):void {
  const expected=new Set(inventory),covered=new Set<string>();
  if(!expected.size)throw new Error("tooling test inventory is empty");
  for(const path of collected){
    if(!expected.has(path))throw new Error(`stale or unknown tooling test entry: ${path}`);
    if(covered.has(path))throw new Error(`tooling test entry collected more than once: ${path}`);
    covered.add(path);
  }
  const missing=[...expected].filter(path=>!covered.has(path));
  if(missing.length)throw new Error(`tooling tests not collected:\n${missing.join("\n")}`);
}
export function discoverToolingTests(root:string):{files:string[];inventoryCount:number} {
  const inventory=toolingTestInventory(root),files=collectToolingTests(root);
  validateToolingCoverage(inventory,files);
  validateToolingCompilerReads(files.map(file=>({file,source:readFileSync(join(root,file),'utf8')})));
  return {files,inventoryCount:inventory.length};
}
/** What a collection runs: every collected entry, or the listed ones. */
export type ToolingCollection={run:string[];deferred:string[];deleted:string[]};
/**
 * The entries a `--collect` run starts: the listed files when a landing lists
 * them, else every collected entry, less the deferred ones. A listed or deferred path must be a collected entry; one the
 * change deleted is reported, not run. Anything else is refused by name, so a
 * narrowed list can never name a file the step does not own.
 */
export function toolingCollection(selection:{files:readonly string[]},listed:readonly string[],deferred:readonly string[],exists:(path:string)=>boolean):ToolingCollection{
  const owned=new Set(selection.files),deleted=new Set<string>();
  const check=(path:string,role:string):boolean=>{
    if(owned.has(path))return true;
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
