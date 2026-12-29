// The Cargo targets the `tests` step runs, by root source, for its scheduling
// forecast before a build names them.
import {relative,sep} from 'node:path';
import {cargoOutput} from './cargo.ts';

type Metadata={packages:{targets:{src_path:string;test:boolean}[]}[]};

/** Every workspace target `cargo test` runs, each once. */
export function rustTestTargets(root:string,env:NodeJS.ProcessEnv=process.env):string[]{
  const {packages}=JSON.parse(cargoOutput(['metadata','--format-version','1','--offline','--no-deps'],{cwd:root,env,encoding:'utf8',maxBuffer:1<<28})) as Metadata;
  return [...new Set(packages.flatMap(row=>row.targets.filter(target=>target.test).map(target=>relative(root,target.src_path).split(sep).join('/'))))].sort();
}
