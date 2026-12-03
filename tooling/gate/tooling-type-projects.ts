// The checker's registry is shared by checkout and historical-root checks.
import {existsSync,readFileSync,lstatSync} from 'node:fs';
import {join,relative,sep} from 'node:path';
import {fileURLToPath} from 'node:url';
import {fileInput} from './reader-inputs/main.ts';
import {TOOLING_DIAGNOSTICS,parseDiagnosticRecord,type DiagnosticRecord} from './tooling-type-records.ts';
const ROOT=fileURLToPath(new URL('../..',import.meta.url));
export const TYPE_PROJECT_REGISTRY = fileInput(new URL('./tsconfig.tooling-types.json', import.meta.url));
export type TypeProject={config:string;policy:'tooling'|'product'|'javascript';population:{directory:string;member?:string;recursive?:boolean}[]};
type ProjectReference = Omit<TypeProject, 'config'> & { path: string };
const { references } = JSON.parse(readFileSync(TYPE_PROJECT_REGISTRY, 'utf8')) as { references: ProjectReference[] };
export const TYPE_PROJECTS: readonly TypeProject[] = references.map(({ path, policy, population }) => ({
  config: relative(ROOT, fileURLToPath(new URL(path, TYPE_PROJECT_REGISTRY))).split(sep).join('/'),
  policy,
  population,
}));

export const typeProjectName=(definition:TypeProject)=>definition.config;
/** Only the owner observing no directory entry can discharge a lost inventory member. */
export function absentTypeModules(root:string,actual:readonly string[],previous:readonly string[]):ReadonlySet<string>{
  const present=new Set(actual),absent=new Set<string>();
  for(const file of previous)if(!present.has(file)&&lstatSync(join(root,file),{throwIfNoEntry:false})===undefined)absent.add(file);
  return absent;
}
export function readTypeRecord(root:string):DiagnosticRecord {
  const path=join(root,TOOLING_DIAGNOSTICS);return existsSync(path)?parseDiagnosticRecord(JSON.parse(readFileSync(path,'utf8'))):{version:2,projects:{}};
}
export function pendingTypeProjects(root:string):string[]{
  const recorded=readTypeRecord(root);
  return TYPE_PROJECTS.map(typeProjectName).filter(name=>existsSync(join(root,name))&&!recorded.projects[name]);
}
