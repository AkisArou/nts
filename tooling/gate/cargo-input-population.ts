// Acquisition and both reusable-key validators use this same name population.
// Existing file keys validate bytes/modes; this also notices newly chosen files.
export function cargoInputNames(files:readonly {path:string}[]):string[]{
  return [...new Set(files.filter(row=>/(^|\/)Cargo.toml$/.test(row.path)||['Cargo.lock','rust-toolchain.toml'].includes(row.path)||row.path.startsWith('.cargo/')).map(row=>row.path))].sort();
}
export function changedCargoInputName(before:readonly string[],files:readonly {path:string}[]):string|undefined{
  const current=cargoInputNames(files),old=new Set(before),now=new Set(current);
  return [...new Set([...before,...current])].sort().find(path=>old.has(path)!==now.has(path));
}

/** Cargo metadata probes conventional target directories and files in its
 * workspace packages. The directory scans own membership and the file
 * probes own metadata. */
export function cargoDiscoveryPaths(manifests:readonly string[],read:(manifest:string)=>string){
  const files:string[]=[],directories:string[]=[];
  for(const manifest of manifests){
    const source=read(manifest);
    const start=/^[ \t]*\[package\][ \t]*(?:#[^\r\n]*)?\r?$/m.exec(source);
    if(!start)continue;
    const settings=source.slice(start.index+start[0].length).split(/^[ \t]*\[/m,1)[0]!;
    const setting=(name:string)=>new RegExp('^[ \\t]*'+name+'[ \\t]*=[ \\t]*([^\\r\\n#]+)','m').exec(settings)?.[1]?.trim();
    const prefix=manifest.slice(0,-'Cargo.toml'.length);
    if(setting('build')===undefined||setting('build')==='true')files.push(prefix+'build.rs');
    files.push(prefix+'src/lib.rs');
    if(setting('autobins')!=='false'){files.push(prefix+'src/main.rs');directories.push(prefix+'src/bin');}
    if(setting('autoexamples')!=='false')directories.push(prefix+'examples');
    if(setting('autotests')!=='false')directories.push(prefix+'tests');
    if(setting('autobenches')!=='false')directories.push(prefix+'benches');
    if(setting('readme')===undefined||setting('readme')==='true')
      files.push(prefix+'README',prefix+'README.md',prefix+'README.txt');
  }
  return {files,directories};
}
