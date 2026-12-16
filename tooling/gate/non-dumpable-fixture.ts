// A real process its own user cannot inspect: prctl(PR_SET_DUMPABLE, 0) makes
// its /proc links root-owned. It enters the directory it is given, prints
// "ready", and lives until its stdin closes.
import {join} from 'node:path';
import {spawnTest} from './test-wait.ts';

const SOURCE='#include <sys/prctl.h>\n#include <unistd.h>\n#include <stdio.h>\nint main(int argc,char **argv){if(argc!=2||chdir(argv[1])||prctl(PR_SET_DUMPABLE,0))return 2;puts("ready");fflush(stdout);char byte;while(read(0,&byte,1)>0){}return 0;}\n';

export function buildNonDumpable(directory:string,env:NodeJS.ProcessEnv):string{
  const executable=join(directory,'non-dumpable');
  const build=spawnTest('clang',['-x','c','-','-o',executable],{input:SOURCE,env,encoding:'utf8'});
  if(build.status!==0)throw Error('non-dumpable fixture build failed: '+(build.error?.message??build.stderr));
  return executable;
}
