// The rust-inputs step reads its tree's declared runtime inputs beside its
// tests (#1807), so its coverage can validate each capture while the capture
// is written. It runs in this worker thread, below the tests' CPU priority
// (Linux keeps a nice value per thread, and what it starts inherits it), with
// an environment that holds no step instrument: what it reads, or fails to,
// is answered to the step, and never published as the step's verdict.
import {parentPort} from 'node:worker_threads';
import {getPriority,setPriority} from 'node:os';
import {declaredRustInputs} from './rust-input-declarations.ts';
import {infrastructureProbe} from './infrastructure-probe.ts';
import {gitArguments} from './git-arguments/main.ts';
import {BESIDE_TESTS_NICENESS} from './rust-input-coverage-pool.ts';

if(!parentPort)throw Error('the rust-inputs declarations worker runs in a worker thread');
setPriority(0,Math.min(19,getPriority(0)+BESIDE_TESTS_NICENESS));
const root=infrastructureProbe({purpose:'rust-inputs tree',command:'git',args:gitArguments(['rev-parse','--show-toplevel']),cwd:process.cwd()}).stdout.trim();
parentPort.postMessage({root,targets:declaredRustInputs(root)});
