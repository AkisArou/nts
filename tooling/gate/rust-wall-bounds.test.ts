import assert from 'node:assert/strict';
import {test} from 'node:test';
import {inspectRustWallBounds} from './rust-wall-bounds.ts';

test('a test running a program under coreutils timeout is refused',()=>{
  for(const source of [
    'fn run(){let out=std::process::Command::new("timeout").arg("120").arg(&binary).output();}',
    'fn run(){checked(Command::new("timeout").arg("60").arg(path));}',
    'fn run(){let mut run=Command::new("/usr/bin/timeout");run.arg("120");}',
    'fn run(){Command::new(r"timeout").arg("1");}',
  ]){
    const problems=inspectRustWallBounds('compiler/x/tests/case.rs',source,true);
    assert.equal(problems.length,1,source);
    assert.match(problems[0]!,/^compiler\/x\/tests\/case\.rs:1: .*bounded_run\.rs$/);
  }
  assert.equal(inspectRustWallBounds('crate/src/lib.rs','#[cfg(test)] mod tests { fn run(){Command::new("timeout");} }').length,1);
  assert.equal(inspectRustWallBounds('crate/src/lib.rs','#[test] fn run(){Command::new("timeout");}').length,1);
});

test('the bounded owner, other programs, mentions and production code pass',()=>{
  for(const source of [
    'fn run(){let run=crate::bounded_run::command(&binary,120).run();}',
    'fn run(){Command::new("prlimit").arg("--cpu=2:3").arg("node");}',
    'fn run(){Command::new("timeouts");Command::new("clang").arg("timeout");}',
    '// Command::new("timeout") was a wall bound.\nfn run(){let text="Command::new(\\"timeout\\")";}',
    'fn run(){let timeout=Duration::from_secs(1);socket.set_timeout(timeout);}',
  ])assert.deepEqual(inspectRustWallBounds('compiler/x/tests/case.rs',source,true),[],source);
  assert.deepEqual(inspectRustWallBounds('crate/src/lib.rs','fn run(){Command::new("timeout");}'),[]);
});
