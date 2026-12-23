// A command that owns a capture and validates it in the pool, as the
// rust-inputs step does (#1773): the capture's closer is registered first and
// the pool's drain after it. It prints each start, a line when the pool hands
// its results over (where the step goes on to read the reports), and, as the
// capture is removed, how many workers are still alive.
//
// By default its stand-in workers hold every capture, so a signal always finds
// them in flight. With `result-then-signal` every capture is answered, and the
// command signals itself as the pool begins to end its workers: the signal is
// handled after the last result and before the first worker exits.
import type {Worker} from 'node:worker_threads';
import {runAsCommand,registerCommandCloser} from '../differential/command-entry/main.ts';
import {validateCaptures} from './rust-input-coverage-pool.ts';
import {standIns,standInJob} from './rust-input-coverage-pool-fixture.ts';

const resultFirst=process.argv[2]==='result-then-signal';

runAsCommand(import.meta.url,async()=>{
  const pool=standIns({hold:!resultFirst,started:file=>console.log('started '+file)});
  registerCommandCloser('fixture capture',{close:()=>{console.log('capture removed with '+pool.alive()+' workers alive');}});
  let signalled=false;
  // The first termination sends SIGTERM and lets its worker end only when the
  // command cancels: the pool's own cancellation has run by the time that
  // worker can exit, since a worker's exit is heard on a later turn.
  const signalAtTermination=(worker:Worker):Worker=>{
    const terminate=worker.terminate.bind(worker);
    worker.terminate=()=>{
      if(signalled)return terminate();
      signalled=true;
      const ended=new Promise<number>(resolve=>worker.once('exit',resolve));
      registerCommandCloser('fixture termination',{cancel:()=>{void terminate();},close:async()=>{await ended;}});
      process.kill(process.pid,'SIGTERM');
      return ended;
    };
    return worker;
  };
  await validateCaptures({jobs:[standInJob('a'),standInJob('b')],pool:{width:2,memoryBytes:Number.POSITIVE_INFINITY},cost:()=>1,
    create:resultFirst?()=>signalAtTermination(pool.create()):pool.create,register:registerCommandCloser});
  console.log('results handed over');
});
