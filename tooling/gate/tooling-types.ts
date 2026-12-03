// The normal command checks the projects in this checkout.
import {existsSync} from 'node:fs';
import {join,relative,resolve,sep} from 'node:path';
import {fileURLToPath,pathToFileURL} from 'node:url';
import {moduleMembers,projectConfig} from './reader-inputs/main.ts';
import {readTypeRecord} from './tooling-type-projects.ts';
import {checkTypeInventory,checkTypeProjects,writeTypeProjectRecord} from './tooling-type-checker.ts';
import {pendingLine,improvedLine} from '../records/pending.ts';
import {TOOLING_DIAGNOSTICS,parseDiagnosticRecord} from './tooling-type-records.ts';
import {emitInventory,inventoryPolicy} from './landing-inventory-output.ts';

export * from './tooling-type-checker.ts';

const CHECKOUT_PROJECT = projectConfig(new URL('./tsconfig.tooling-types.json', import.meta.url), 'type-check');
const ROOT = fileURLToPath(new URL('../..', CHECKOUT_PROJECT.url));
// Population validation reads every binding, even if the config omitted one.
moduleMembers(new URL('../../runtime/node/', import.meta.url), 'bindings.node.mjs');

if(process.argv[1]&&pathToFileURL(resolve(process.argv[1])).href===import.meta.url){
  try{
    const args=process.argv.slice(2);if(args.some(arg=>!['--record','--record-pending','--initialize','--json'].includes(arg)))throw Error('usage: tooling-types.ts [--record | --record-pending] [--json]');
    if(args.includes('--initialize')&&(!args.includes('--record')||existsSync(join(ROOT,TOOLING_DIAGNOSTICS))))throw Error('--initialize requires --record and an absent tooling diagnostic record');
    const landing=inventoryPolicy('tooling-types');
    if(landing&&args.some(arg=>arg.startsWith('--record')))throw Error('landing inventory checks cannot write to the source tree');
    if(!landing&&!args.includes('--initialize')&&!existsSync(join(ROOT,TOOLING_DIAGNOSTICS)))throw Error('tooling diagnostic record is missing');
    const baseline=landing?.baseline['tooling-types'];
    if(landing&&baseline===undefined)throw Error('landing tooling diagnostic baseline is missing');
    const root=ROOT,result=checkTypeProjects(root),previous=baseline===undefined?readTypeRecord(root):parseDiagnosticRecord(JSON.parse(baseline)),changes=checkTypeInventory(result,previous,landing?.pendingTypes,landing?.observe);
    if(changes.problems.length){console.error(changes.problems.join('\n'));
      for(const [name,row]of Object.entries(result.projects))for(const diagnostic of row.diagnostics){
        const file=diagnostic.fileName?relative(root,diagnostic.fileName).split(sep).join('/'):undefined;
        if(file&&previous.projects[name]&&(row.counts[file]??0)>(previous.projects[name]?.counts[file]??0))console.error(`${name}: ${file}:${(diagnostic.startPosition?.line??0)+1}:${(diagnostic.startPosition?.character??0)+1} TS${diagnostic.code}: ${diagnostic.text}`);
      }process.exitCode=1;}else{
      if(args.includes('--record')||args.includes('--record-pending'))writeTypeProjectRecord(join(root,TOOLING_DIAGNOSTICS),result,previous,args.includes('--record-pending')||args.includes('--initialize'));
      if(landing?.emit&&changes.body!==undefined)emitInventory('tooling-types',changes.body);
      for(const name of changes.pending)console.log(pendingLine(name,TOOLING_DIAGNOSTICS));
      if(!landing?.emit)for(const name of new Set([...changes.improved,...changes.stale]))console.log(improvedLine(name,TOOLING_DIAGNOSTICS,'previous measurement','rechecked current inputs without a diagnostic increase'));
      if(args.includes('--json'))console.log(JSON.stringify(result,null,2));
      else console.log(`strict types: ${Object.keys(result.projects).length} projects; ${Object.values(result.projects).reduce((n,row)=>n+row.modules.length,0)} checked modules; ${changes.pending.length} pending project(s)`);
    }
  }catch(error){console.error(error instanceof Error?error.stack:String(error));process.exitCode=1;}
}
