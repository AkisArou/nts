import {testEnvironmentHandoff} from './test-environment.ts';
import {ACCEPTED_BASE} from './accepted-revision-data.ts';
// A private installation proves which executable a launch selected. Other
// invocations run the test's real Node; no host installation is created.
import {mkdirSync,writeFileSync} from "node:fs";
import {dirname,join} from "node:path";

export function nodeInstallation(installations:string,pin:string,log:string,reported=pin):string{
  const node=join(installations,pin,"bin/node");mkdirSync(dirname(node),{recursive:true});
  const handoff=testEnvironmentHandoff(["NTS_GATE_LOCK_FD","NTS_GATE_SCOPE_EXPECTED","NTS_GATE_SETUP_ONLY","NTS_MACHINE_JOB","NTS_MEMORY_PRIORITY","NTS_GATE_STEPS","NTS_GATE_TARGET","NTS_GATE_TREE","NTS_CHECKERS","CARGO_TARGET_DIR","CANDIDATE_VERSION",ACCEPTED_BASE]);
  // Node's startup marks nonstandard descriptors close-on-exec. Keep this
  // entry in a process that can pass them through to the real Node unchanged.
  writeFileSync(node,`#!/usr/bin/python3
import json
import os
import subprocess
import sys

args = sys.argv[1:]
with open(${JSON.stringify(log)}, 'a', encoding='utf-8') as calls:
    calls.write(json.dumps(args, separators=(',', ':')) + '\\n')
if args[:1] == ['--version']:
    print(${JSON.stringify("v"+reported)})
else:
    node = ${JSON.stringify(process.execPath)}
    environment = json.loads(subprocess.check_output([node, '-e', ${JSON.stringify(`process.stdout.write(JSON.stringify(${handoff}))`)}]))
    os.execve(node, [node, *args], environment)
`,{mode:0o755});
  return node;
}
