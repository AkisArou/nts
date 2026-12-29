// The corpus region: every path a compiled-program corpus project's Program
// may read. A graph that places a corpus project from its config alone
// (module-closure.ts's declaredCorpus) refuses a read outside it, naming the
// project and the path; widen the region here, from a measured run.
//
// Measured over all 626 compiled-program requests of one selector graph
// (~/.cache/nts-scratch/1136/s2/reach.json): their Programs read tests/,
// compiler/, benchmarks/ and runtime/ (runtime/node/internal, runtime/native's
// declarations, runtime/ecmascript/src, runtime/web-platform/src), the root
// tsconfig.fixtures.json and tsconfig.base.json, package.json files and
// installed packages.
import {installationSelectionPath} from '../inputs/dependency-input-names.ts';

const DIRECTORIES=['tests','compiler','benchmarks','runtime'] as const;

/** Whether a repository-relative path lies in the corpus region. */
export function inCorpusRegion(path:string):boolean{
  if(DIRECTORIES.some(directory=>path===directory||path.startsWith(directory+'/')))return true;
  if(/^tsconfig[^/]*\.json$/.test(path))return true;
  return installationSelectionPath(path)||path.split('/').includes('node_modules');
}

/** A corpus project that reads outside the region. */
export class CorpusRegionEscape extends Error{
  readonly project:string;readonly path:string;
  constructor(project:string,path:string,how:string){
    super(`corpus project ${project} ${how} ${path}, outside the corpus region (tooling/gate/corpus-region.ts): a compiled-program project may read only the region`);
    this.name='CorpusRegionEscape';this.project=project;this.path=path;
  }
}
