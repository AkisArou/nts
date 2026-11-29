// The corpus region: every path a compiled-program corpus project's Program
// may read. A change with no path in it cannot change any corpus Program's
// reach, so the selector answers it without building one ('declared'); a
// change with a path in it builds every corpus Program and checks each read
// against this region ('checked'). A read outside it refuses the change,
// naming the project and the path: the region is widened here, from a
// measured 'checked' run, never silently by a consumer.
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

/** How a selector graph treats compiled-program corpus projects. */
export type CorpusProjects='declared'|'checked';

/** The mode a change's question needs: 'declared' only when no changed path,
 * either side of a rename, lies in the region, is one of the installation
 * catalog's `pins` (a corpus Program reading an installed package reads
 * through them) or is a shell or Python script; null pins, a catalog that is
 * not current, need 'checked'. */
export function corpusProjectsFor(paths:Iterable<string>,pins:ReadonlySet<string>|null):CorpusProjects{
  if(pins===null)return 'checked';
  // A changed shell or Python script can launch any module, and the selector
  // reads such scripts by inference, so what they newly reach is not known.
  for(const path of paths)if(inCorpusRegion(path)||pins.has(path)||/\.(?:sh|py)$/.test(path))return 'checked';
  return 'declared';
}

/** A corpus project that reads outside the region. It refuses the change
 * being selected; it is not an infrastructure failure. */
export class CorpusRegionEscape extends Error{
  readonly project:string;readonly path:string;
  constructor(project:string,path:string,how:string){
    super(`corpus project ${project} ${how} ${path}, outside the corpus region (tooling/gate/corpus-region.ts): a compiled-program project may read only the region`);
    this.name='CorpusRegionEscape';this.project=project;this.path=path;
  }
}
