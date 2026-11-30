import {posix} from 'node:path';
import {oracleRecipePaths} from './oracle-recipe-paths.ts';

export type SourceBinary='nts'|'nts-bench';
export const ORACLE_RECIPE_PATH='tooling/differential/oracle-runtime.ts';

/** A root line is shared with source_identity.rs. An @ entry expands the
 * differential build's own inventory relative to the entry's directory. */
export function binarySourceRoots(binary:SourceBinary|'pinned',text:string,read:(path:string)=>string):string[]{
  const line=text.split('\n').find(entry=>entry.startsWith(binary+':'));
  if(!line)throw Error('tooling/cli/source-roots.txt names no roots for '+binary);
  return line.slice(binary.length+1).trim().split(/\s+/).flatMap(entry=>{
    const recipe=entry.startsWith('@')?entry.slice(1):entry;
    if(recipe.split('/').some(part=>!part||part==='.'||part==='..')||recipe.includes('\\'))
      throw Error('tooling/cli/source-roots.txt has a non-portable path: '+entry);
    if(recipe===entry)return [entry];
    if(recipe!==ORACLE_RECIPE_PATH)throw Error('tooling/cli/source-roots.txt has an unknown recipe: '+entry);
    return [recipe,...oracleRecipePaths(read(recipe),recipe).map(path=>posix.join(posix.dirname(recipe),path))];
  });
}
