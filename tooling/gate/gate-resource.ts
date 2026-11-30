// The existing pinned.sh tree lock, held across setup and gate execution.
// Acquire this before the landing lock. A snapshot only tries the latter:
// a caller that started first may hold it while waiting for pinned.sh's tree lock.
import type { StdioOptions } from "node:child_process";
import { closeSync, fstatSync, mkdirSync, openSync, readFileSync, statSync } from "node:fs";
import { dirname, join,relative } from "node:path";
import {fileURLToPath} from 'node:url';
import {lockDescriptorSync} from '../differential/file-lock.ts';
import {fileInput} from './reader-inputs/main.ts';

const HANDOFF = 8;
const handoffScript = fileInput(new URL('./pinned.sh', import.meta.url));
export function supportsResourceHandoff(root: string): boolean {
  const script=relative(fileURLToPath(new URL('../..',import.meta.url)),fileURLToPath(handoffScript));
  return readFileSync(join(root,script),"utf8").includes("\n# nts-gate-tree-lock-handoff: 8\n");
}
export class GateResource {
  readonly fd: number;
  private constructor(fd: number) { this.fd = fd; }
  static tryAcquire(path: string): GateResource | null {
    mkdirSync(dirname(path), {recursive:true});
    const resource = new GateResource(openSync(path,"a"));
    let locked = false;
    try {
      locked = lockDescriptorSync(resource.fd, `gate resource ${path}`);
      return locked ? resource : null;
    } finally {
      if (!locked) resource.close();
    }
  }
  static inherited(path: string): GateResource | null {
    if (process.env.NTS_GATE_LOCK_FD !== String(HANDOFF)) return null;
    const descriptor=fstatSync(HANDOFF), file=statSync(path);
    if (descriptor.dev !== file.dev || descriptor.ino !== file.ino) throw new Error("gate lock descriptor names another file");
    const resource=new GateResource(HANDOFF);
    if (!lockDescriptorSync(resource.fd, `inherited gate resource ${path}`)) throw new Error("gate lock descriptor is not held");
    return resource;
  }
  stdio(output: "pipe" | "inherit"): StdioOptions {
    const descriptors: StdioOptions = ["ignore",output,output,null,null,null,null,null,this.fd];
    return descriptors;
  }
  env(): NodeJS.ProcessEnv { return {...process.env,NTS_GATE_LOCK_FD:String(HANDOFF)}; }
  close(): void { closeSync(this.fd); }
}
