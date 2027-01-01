import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {existsSync,mkdirSync,readFileSync,symlinkSync,writeFileSync} from 'node:fs';
import {join,relative,resolve} from 'node:path';
import {test} from 'node:test';
import {fileURLToPath} from 'node:url';
import {OUTCOME_ORACLE_PRELOADS} from '../conformance/outcomes-project.ts';
import {oracleWorkspaceEnvironment,oracleWorkspaceFixture} from '../differential/oracle-workspace-fixture.ts';
import {gitArguments} from '../gate/git-arguments/main.ts';
import {copyFixtureProject} from '../gate/module-closure-fixture.ts';
import {fixtureInput} from '../gate/reader-inputs/main.ts';
import {fixtureEnvironment} from '../gate/test-environment.ts';
import {ownMemoryEnv} from '../gate/test-memory.ts';
import {testScratch} from '../gate/test-scratch.ts';

test('outcomes measures a new fixture selected from a completed comparison',t=>{
  const root=testScratch(t,'nts-pending-outcome');
  const fixture=join(root,'fixture'),pin=join(root,'pin');
  mkdirSync(fixture);mkdirSync(pin);
  const sourceRoot=fileURLToPath(new URL('../..',import.meta.url));
  const binary=resolve(sourceRoot,process.env.NTS_BIN??'target/release/nts');
  assert.ok(existsSync(binary),'compiler missing: '+binary);
  symlinkSync(binary,join(pin,'nts'));
  writeFileSync(join(pin,'provenance.json'),JSON.stringify({sha:'a'.repeat(40),clean:true,applied:null}));
  const {cache}=oracleWorkspaceFixture(t,fixture,{mode:'private',coldInstall:true});
  const chosen='new-outcome',control='other-outcome';
  for(const name of [chosen,control]){
    const source=join(fixture,'tests/outcomes',name,'src');
    mkdirSync(source,{recursive:true});
    writeFileSync(join(source,'main.ts'),'observe("value", String(3));\ndone();\n');
  }
  for(const name of ['tests/programs','tests/refusals','runtime/node','runtime/web-platform'])
    mkdirSync(join(fixture,name),{recursive:true});
  const project=fixtureInput(new URL('../conformance/tsconfig.json',import.meta.url),{dataNamespaces:{}});
  copyFixtureProject(project,fixture,{
    entries:['tooling/conformance/outcomes-check.ts','tooling/conformance/integrity.ts'],
    oracleEntries:OUTCOME_ORACLE_PRELOADS.map(path=>relative(sourceRoot,path)),
    dataNamespaces:{
      'tests/outcomes':'private pending outcomes','tests/programs':'empty private programs',
      'tests/refusals':'empty private refusals','runtime/node':'empty private node runtime','runtime/web-platform':'empty private web runtime',
    },
  });
  const env=fixtureEnvironment(t);
  const git=spawnSync('git',gitArguments(['add','tests/outcomes']),{cwd:fixture,env,encoding:'utf8'});
  assert.equal(git.status,0,git.stderr);
  const run=(args:string[])=>spawnSync(process.execPath,['tooling/conformance/outcomes-check.ts',...args],{
    cwd:fixture,encoding:'utf8',env:ownMemoryEnv(join(root,'memory'),oracleWorkspaceEnvironment(t,cache,fixtureEnvironment(t,{
      NTS_BIN:join(pin,'nts'),NTS_CENSUS_OBJECT_CACHE:join(root,'objects'),
    }))),
  });
  const check=run([]);
  assert.equal(check.status,0,check.stdout+check.stderr);
  assert.match(check.stdout,/pending: tests\/outcomes\/new-outcome is not recorded/);
  const record=join(fixture,'tests/outcomes',chosen,'outcome.json');
  assert.equal(existsSync(record),false);
  const write=run(['--record-pending',chosen]);
  assert.equal(write.status,0,write.stdout+write.stderr);
  assert.match(write.stdout,/integrity: clean over the recorded fixture/);
  const saved=JSON.parse(readFileSync(record,'utf8'));
  assert.equal(saved.category,'agrees');
  assert.match(saved.nts,/Observed: value=3;/);
  assert.equal(existsSync(join(fixture,'tests/outcomes',control,'outcome.json')),false);
});
