// Test infrastructure only. A test's transient unit starts through the user
// manager's owner (user-manager.ts), so a manager that never answered is the
// UserManagerError the tooling runner holds a file for, never an assertion
// about systemd-run's exit status. What the unit's payload did stays the
// test's to judge.
import {spawnSync,type SpawnOptions,type SpawnSyncOptionsWithStringEncoding} from 'node:child_process';
import {startTransientUnit,transientUnit,type TransientUnitResult} from './user-manager.ts';
import {TEST_HANG_MS,testProcessResult} from './test-wait.ts';
import {testEnvironment} from './test-environment.ts';

/** `systemd-run --user args`, waited for under the shared test hang guard. */
export function spawnTestUnit(args:readonly string[],options:Omit<SpawnSyncOptionsWithStringEncoding,'encoding'|'timeout'>={},
  what=['systemd-run',...args.filter(arg=>arg.startsWith('--unit=')).slice(0,1)].join(' ')):TransientUnitResult{
  return transientUnit(args,{...options,env:options.env??testEnvironment(),timeout:TEST_HANG_MS},
    (command,argv,spawnOptions)=>testProcessResult(spawnSync(command,argv,spawnOptions),what));
}

/** `systemd-run --user args` as a child whose output the test reads as it
 * comes; `ended` rejects with the manager's fault, or settles with the result. */
export function startTestUnit(args:readonly string[],options:Omit<SpawnOptions,'stdio'>={}):ReturnType<typeof startTransientUnit>{
  return startTransientUnit(args,{...options,env:options.env??testEnvironment()});
}
