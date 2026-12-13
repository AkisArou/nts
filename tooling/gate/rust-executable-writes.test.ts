import assert from 'node:assert/strict';
import {test} from 'node:test';
import {executeModeLiterals,inspectRustExecutableWrites} from './rust-executable-writes.ts';

test('a test giving a file execute bits in-process is refused',()=>{
  for(const source of [
    '#[test] fn wrapper(){std::fs::write(&p,"#!/bin/sh\\n").unwrap();std::fs::set_permissions(&p,std::fs::Permissions::from_mode(0o755)).unwrap();}',
    '#[test] fn wrapper(){std::fs::set_permissions(&p,Permissions::from_mode(0o7_00u32)).unwrap();}',
    '#[test] fn wrapper(){std::fs::set_permissions(&p,Permissions::from_mode(0x1ed)).unwrap();}',
    '#[test] fn wrapper(){std::fs::set_permissions(&p,Permissions::from_mode(493)).unwrap();}',
    '#[test] fn shim(){let mut mode=meta.permissions();std::os::unix::fs::PermissionsExt::set_mode(&mut mode,0o755);}',
    '#[test] fn shim(){permissions.set_mode(permissions.mode()|0o100);}',
    '#[test] fn tool(){std::fs::OpenOptions::new().write(true).create(true).mode(0o744).open(&p).unwrap();}',
    '#[cfg(all(test,unix))] fn helper(){std::fs::set_permissions(&p,Permissions::from_mode(0o711)).unwrap();}',
    '#[cfg(test)] mod tests { fn helper(){Permissions::from_mode(0o755);} }',
    '#[test] fn second(){std::fs::copy(env!("CARGO_BIN_EXE_nts"),&other).expect("copy");}',
    '#[test] fn second(){let nts=env!("CARGO_BIN_EXE_nts");fs::copy(nts,dir.join("nts")).unwrap();}',
    '#[test] fn second(){let me=std::env::current_exe().unwrap();if ok {std::fs::copy(&me,&other).unwrap();}}',
    '#[test] fn second(){std::fs::copy(&script,&copy).unwrap();std::fs::set_permissions(&copy,Permissions::from_mode(0o755)).unwrap();}',
    // An owner-made executable rewritten in place (#1555 review: build.rs's PIC test).
    '#[test] fn rewrite(){let wrapper=project.join("cc-wrapper");scratch::write_executable(&wrapper,"a").unwrap();for c in ["gcc"] {run(&wrapper);} std::fs::write(&wrapper,"b").expect("failing probe");}',
    '#[test] fn rewrite(){scratch::write_executable(dir.join("cc"),"a").unwrap();if fail {std::fs::File::create(dir.join("cc")).unwrap();}}',
    '#[test] fn rewrite(){scratch::copy_executable(env!("CARGO_BIN_EXE_nts"),&other).unwrap();std::fs::OpenOptions::new().append(true).open(&other).unwrap();}',
    '#[test] fn rewrite(){scratch::write_executable(&tool,"a").unwrap();std::fs::copy(&replacement,&tool).unwrap();}',
  ])assert.equal(inspectRustExecutableWrites('crate/src/lib.rs',source).length,1,source);
  assert.equal(inspectRustExecutableWrites('crate/tests/case.rs','fn helper(){Permissions::from_mode(0o755);}',true).length,1);
});

test('directories, modes without execute bits, masks and production code pass',()=>{
  for(const source of [
    // tooling/differential's snapshot cleanup: production, and a directory.
    'fn writable(path:&Utf8Path){if !std::fs::symlink_metadata(path)?.is_dir(){return Ok(());} let mut permissions=std::fs::metadata(path)?.permissions();permissions.set_mode(permissions.mode()|0o700);std::fs::set_permissions(path,permissions)?;}',
    'fn tool(){std::fs::set_permissions(&p,Permissions::from_mode(0o755)).unwrap();}',
    '#[test] fn directory(){std::fs::DirBuilder::new().recursive(true).mode(0o755).create(&p).unwrap();}',
    '#[test] fn directory(){let mut builder=DirBuilder::new();builder.mode(0o700);}',
    '#[test] fn read_only(){std::fs::set_permissions(&p,Permissions::from_mode(0o444)).unwrap();}',
    '#[test] fn private(){std::fs::set_permissions(&p,Permissions::from_mode(0o600)).unwrap();}',
    '#[test] fn stripped(){permissions.set_mode(permissions.mode()&!0o111);}',
    '#[test] fn observed(){assert_eq!(meta.mode()&0o777,0o755);}',
    '#[test] fn quoted(){let text=r#"Permissions::from_mode(0o755)"#;} // from_mode(0o755)',
    '#[test] fn owner(){scratch::write_executable(&p,"#!/bin/sh\\n").unwrap();}',
    '#[test] fn owner(){scratch::copy_executable(env!("CARGO_BIN_EXE_nts"),&other).unwrap();}',
    '#[test] fn data(){std::fs::copy(root.join("runtime/jvm/build.sh"),runtime.join("build.sh")).unwrap();Command::new("sh").arg(runtime.join("build.sh"));}',
    '#[test] fn into_it(){std::fs::copy(&fixture,dir.join(env!("CARGO_BIN_EXE_nts"))).unwrap();}',
    'fn production(){std::fs::copy(executable,bundle.join(name)).unwrap();std::fs::copy(std::env::current_exe()?,&to)?;}',
    // A fresh owner path for the second executable, and reads of the first.
    '#[test] fn fresh(){scratch::write_executable(&wrapper,"a").unwrap();scratch::write_executable(project.join("failing-cc-wrapper"),"b").unwrap();std::fs::read(&wrapper).unwrap();std::fs::File::open(&wrapper).unwrap();std::fs::write(project.join("trace"),"").unwrap();}',
    '#[test] fn one(){scratch::write_executable(&wrapper,"a").unwrap();} #[test] fn other(){std::fs::write(&wrapper,"b").unwrap();}',
  ])assert.deepEqual(inspectRustExecutableWrites('crate/src/lib.rs',source),[],source);
});

test('mode literals are read in every Rust base and grant only by an execute bit',()=>{
  assert.deepEqual(executeModeLiterals('0o755'),[0o755]);
  assert.deepEqual(executeModeLiterals('0x1ed | 0b1000000'),[0o755,0o100]);
  assert.deepEqual(executeModeLiterals('0o644 & !0o111'),[]);
  assert.deepEqual(executeModeLiterals('mode2 + x.0'),[]);
});
