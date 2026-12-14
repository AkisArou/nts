import assert from 'node:assert/strict';
import {test} from 'node:test';
import {ownUnit} from './scopes/bound-slice.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {ownUserManagerPeer} from './user-manager.ts';
import {managerUnitPath,methodCall,methodReply,messageSize} from './user-manager-peer.ts';

const bytes=(hex:string)=>Buffer.from(hex.replaceAll(/\s/g,''),'hex');
const ping=bytes(`
  6c01000100000000010000005d000000
  01016f00190000002f6f72672f667265656465736b746f702f73797374656d643100000000000000
  02017300190000006f72672e667265656465736b746f702e444275732e5065657200000000000000
  030173000400000050696e6700000000
`);
const active=bytes(`
  6c010001340000000200000078000000
  01016f002a0000002f6f72672f667265656465736b746f702f73797374656d64312f756e69742f6e74735f3265736c696365000000000000
  020173001f0000006f72672e667265656465736b746f702e444275732e50726f7065727469657300
  030173000300000047657400000000000801670002737300
  1d0000006f72672e667265656465736b746f702e73797374656d64312e556e6974000000
  0b000000416374697665537461746500
`);
const pingReply=bytes('6c020001000000000200000008000000 0501750001000000');
const activeReply=bytes(`
  6c0200010f000000030000000f000000
  0501750002000000 0801670001760000
  01730000 0600000061637469766500
`);

test('manager method calls align their headers, strings and body to the D-Bus wire format',()=>{
  assert.deepEqual(methodCall(1,'/org/freedesktop/systemd1','org.freedesktop.DBus.Peer','Ping'),ping);
  assert.equal(managerUnitPath('nts.slice'),'/org/freedesktop/systemd1/unit/nts_2eslice');
  assert.equal(managerUnitPath('8-fixture_a.slice'),'/org/freedesktop/systemd1/unit/_38_2dfixture_5fa_2eslice');
  assert.deepEqual(methodCall(2,managerUnitPath('nts.slice'),'org.freedesktop.DBus.Properties','Get',
    ['org.freedesktop.systemd1.Unit','ActiveState']),active);
});

test('a manager reply must match the request and carry its declared body or error',()=>{
  assert.equal(messageSize(activeReply.subarray(0,16)),activeReply.length);
  assert.equal(methodReply(pingReply,1,''),undefined);
  assert.equal(methodReply(activeReply,2,'v'),'active');
  assert.throws(()=>methodReply(activeReply,1,'v'),/names another request/);
  assert.throws(()=>methodReply(activeReply.subarray(0,-1),2,'v'),/expected a D-Bus method reply/);
  assert.throws(()=>methodReply(activeReply,2,''),/unexpected D-Bus reply signature/);
  const error=bytes(`
    6c030001000000000300000028000000
    04017300130000006f72672e6578616d706c652e526566757365640000000000
    0501750001000000
  `);
  assert.throws(()=>methodReply(error,1,''),/org.example.Refused/);
});

test('the in-process peer authenticates to the user manager and reads the current unit',async t=>{
  const unit=ownUnit();
  assert.ok(unit);
  const manager=ownUserManagerPeer(fixtureEnvironment(t));
  try{
    manager.fence();
    assert.equal(manager.active(unit),'active');
  }finally{await manager.close();}
});
