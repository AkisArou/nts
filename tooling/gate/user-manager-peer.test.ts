import assert from 'node:assert/strict';
import {test} from 'node:test';
import {ownUnit} from './scopes/bound-slice.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {ownUserManagerPeer} from './user-manager.ts';
import {ManagerMessages,managerUnitPath,methodCall,messageSize} from './user-manager-peer.ts';

const bytes=(hex:string)=>Buffer.from(hex.replaceAll(/\s/g,''),'hex');
const ping=bytes(`
  6c010001000000000100000081000000
  01016f00190000002f6f72672f667265656465736b746f702f73797374656d643100000000000000
  02017300190000006f72672e667265656465736b746f702e444275732e5065657200000000000000
  030173000400000050696e6700000000
  06017300180000006f72672e667265656465736b746f702e73797374656d64310000000000000000
`);
const active=bytes(`
  6c0100013400000002000000a0000000
  01016f002a0000002f6f72672f667265656465736b746f702f73797374656d64312f756e69742f6e74735f3265736c696365000000000000
  020173001f0000006f72672e667265656465736b746f702e444275732e50726f7065727469657300
  03017300030000004765740000000000
  06017300180000006f72672e667265656465736b746f702e73797374656d64310000000000000000
  0801670002737300
  1d0000006f72672e667265656465736b746f702e73797374656d64312e556e6974000000
  0b000000416374697665537461746500
`);
const pingReply=bytes(`
  6c020101000000000100000029000000 0501750001000000
  07017300180000006f72672e667265656465736b746f702e73797374656d64310000000000000000
`);
const activeReply=bytes(`
  6c0201010f0000000400000037000000 0501750002000000
  07017300180000006f72672e667265656465736b746f702e73797374656d64310000000000000000
  0801670001760000
  01730000 0600000061637469766500
`);
const signal=bytes(`
  6c040101000000000500000089000000
  01016f00190000002f6f72672f667265656465736b746f702f73797374656d643100000000000000
  02017300180000006f72672e667265656465736b746f702e73797374656d64310000000000000000
  030173000d00000052656c6f6164696e67446f6e65000000
  07017300180000006f72672e667265656465736b746f702e73797374656d64310000000000000000
`);

function messages(...chunks:Buffer[]):ManagerMessages{
  return new ManagerMessages((async function*(){yield* chunks;})(),Buffer.alloc(0),()=>{});
}

test('manager method calls align their headers, strings and body to the D-Bus wire format',()=>{
  assert.deepEqual(methodCall(1,'/org/freedesktop/systemd1','org.freedesktop.DBus.Peer','Ping'),ping);
  assert.equal(managerUnitPath('nts.slice'),'/org/freedesktop/systemd1/unit/nts_2eslice');
  assert.equal(managerUnitPath('8-fixture_a.slice'),'/org/freedesktop/systemd1/unit/_38_2dfixture_5fa_2eslice');
  assert.deepEqual(methodCall(2,managerUnitPath('nts.slice'),'org.freedesktop.DBus.Properties','Get',
    ['org.freedesktop.systemd1.Unit','ActiveState']),active);
});

test('a split manager reply carries the matching serial, sender, and declared body or error',async()=>{
  assert.equal(messageSize(activeReply.subarray(0,16)),activeReply.length);
  assert.equal(await messages(pingReply).reply(1,''),undefined);
  assert.equal(await messages(activeReply.subarray(0,7),activeReply.subarray(7,22),
    activeReply.subarray(22,-1),activeReply.subarray(-1)).reply(2,'v'),'active');
  await assert.rejects(messages(activeReply.subarray(0,-1)).reply(2,'v'),/closed its connection/);
  await assert.rejects(messages(activeReply).reply(2,''),/unexpected D-Bus reply signature/);
  const foreign=Buffer.from(pingReply);
  foreign[32]=0x78;
  await assert.rejects(messages(foreign).reply(1,''),/did not come from/);
  const error=bytes(`
    6c030001000000000300000049000000
    04017300130000006f72672e6578616d706c652e526566757365640000000000
    0501750001000000
    07017300180000006f72672e667265656465736b746f702e73797374656d64310000000000000000
  `);
  await assert.rejects(messages(error).reply(1,''),/org.example.Refused/);
});

test('manager replies behind broadcasts and other serials retain their frame boundaries',async()=>{
  assert.equal(messageSize(signal),signal.length);
  const prefix=Buffer.concat(Array<Buffer>(8192).fill(signal));
  const batch=Buffer.concat([prefix,activeReply,pingReply]);
  assert.equal(await messages(batch.subarray(0,11),batch.subarray(11,101),batch.subarray(101,-3),
    batch.subarray(-3)).reply(1,''),undefined);
});

test('the in-process peer authenticates to the user manager and reads the current unit',async t=>{
  const unit=ownUnit();
  assert.ok(unit);
  const {XDG_RUNTIME_DIR}=fixtureEnvironment(t);
  const manager=ownUserManagerPeer({XDG_RUNTIME_DIR});
  try{
    manager.fence();
    assert.equal(manager.active(unit),'active');
  }finally{await manager.close();}
});
