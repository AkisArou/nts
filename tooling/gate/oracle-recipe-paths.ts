// The oracle's two literal inventory blocks are the source for both Cargo's
// embedded bytes and the compiler's source identity. See oracle-recipe-paths.rs.
export function oracleRecipePaths(source:string,path:string):string[]{
  const lines=source.split(/\r?\n/).map(line=>line.trim());
  const files=new Set<string>();
  for(const [name,opening,closing] of [
    ['EXECUTION_INPUTS','[',']'],['RECIPE_INPUTS','{','}'],
  ]){
    const declaration='const '+name;
    const starts=lines.flatMap((line,index)=>line.startsWith(declaration)?[index]:[]);
    if(starts.length!==1||lines[starts[0]!]!==declaration+'='+opening)
      throw Error(path+': invalid '+name+' declaration');
    const roles=new Set<string>();
    const entries=opening==='['
      ? /^new URL\('\.\/([a-zA-Z0-9_./-]+)',import\.meta\.url\),$/
      : /^([a-zA-Z]+):new URL\('\.\/([a-zA-Z0-9_./-]+)',import\.meta\.url\),$/;
    let index=starts[0]!+1;
    for(;index<lines.length&&lines[index]!==closing+' as const;';index++){
      const match=entries.exec(lines[index]!);
      const file=match?.at(-1);
      if(!file||file.split('/').some(part=>!part||part==='.'||part==='..')||files.has(file)
         ||opening==='{'&&roles.has(match![1]!))
        throw Error(path+':'+(index+1)+': invalid '+name+' entry: '+lines[index]);
      files.add(file);
      if(opening==='{')roles.add(match![1]!);
    }
    if(index===lines.length||index===starts[0]!+1)throw Error(path+': incomplete '+name);
  }
  return [...files];
}
