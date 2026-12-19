// Making an owned tree removable: the one walk the run temporary, the test
// scratch owner and the full check's sweep remove a folder with.
import {chmodSync,lstatSync,readdirSync} from "node:fs";

// A run or a test can leave read-only or mode-000 folders. Restore owner rwx
// on every directory this uid owns, never traversing a link; a folder another
// user owns is refused by name. Names are walked as bytes: one that is not
// UTF-8, which a test writes on purpose, decodes to U+FFFD and names nothing,
// so a walk by strings stopped there and its folder was kept on every prune.
const SLASH=Buffer.from("/");
export function removable(root:string,chmod:(path:Buffer,mode:number)=>void=chmodSync):void {
  const walk=(path:Buffer)=>{
    const info=lstatSync(path);
    if(info.isSymbolicLink()||!info.isDirectory())return;
    if(info.uid!==process.getuid?.())throw new Error("a folder another user owns: "+path.toString());
    chmod(path,(info.mode&0o777)|0o700);
    for(const name of readdirSync(path,{encoding:"buffer"}))walk(Buffer.concat([path,SLASH,name]));
  };
  walk(Buffer.from(root));
}
