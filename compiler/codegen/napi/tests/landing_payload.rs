//! The landing owns one thrown value, whether the throw moved a temporary or
//! acquired a reference to a borrowed host argument.
//! The error arm avoids the public `error` symbol collision tracked by #972.
#![allow(clippy::unwrap_used, clippy::expect_used)]
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

use crate::runtime_objects::RuntimeObjects as _;
use crate::scratch;
use camino::Utf8Path;
use nts_core::hir;
use nts_frontend_ts::Frontend;
use std::process::Command;

use crate::landing_payload_source::SOURCE;

#[test]
fn the_landing_releases_moved_and_borrowed_payloads_once() {
    let root = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize_utf8()
        .unwrap();
    let dir = scratch::ScratchDir::in_target("addon");
    std::fs::write(dir.join("main.ts"), SOURCE).unwrap();
    let config = dir.join("tsconfig.json");
    std::fs::write(
        &config,
        format!(r#"{{"extends":"{root}/tsconfig.fixtures.json","files":["main.ts"]}}"#),
    )
    .unwrap();
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&config)
        .unwrap();
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    let entries = nts_frontend_ts::entry_uris(&config, &snapshot);
    let raw = hir::RawProgram::lower(&snapshot, &entries, &hir::runtime::ForeignTable::default());
    for backend in [hir::backend::Backend::C, hir::backend::Backend::Llvm] {
        let prepared = raw
            .prepare(&hir::PreparationOptions {
                provider: hir::Memory::ReferenceCounting,
                roots: hir::reachable::Roots::EntrySurface,
                ..hir::PreparationOptions::new(backend, nts_core::hir::EntryUnwind::Resuming)
            })
            .unwrap();
        assert_eq!(prepared.program.backend, Some(backend));
        assert_eq!(
            prepared.program.entry_unwind,
            Some(hir::EntryUnwind::Resuming)
        );
        assert!(
            prepared.diagnostics.is_empty(),
            "{:?}",
            prepared.diagnostics
        );
        // Native preparation is equal across C and LLVM (the shared native
        // preparation control asserts this); C also owns the support files.
        let c = nts_codegen_c::emit(&prepared.program, hir::native::NativeAbi::LP64);
        assert!(c.is_complete(), "{:?}", c.diagnostics);
        let addon = nts_codegen_napi::emit(&prepared.program);
        assert!(addon.skipped.is_empty(), "{:?}", addon.skipped);
        // Interpose only the fallible Node-API operation. The production converter
        // and its early return still run, as does the landing's final release.
        let observed = addon
            .source
            .replacen("static void nts_napi_throw(", FAILURE, 1)
            .replacen("NAPI_MODULE_INIT() {", LIVE, 1);
        assert_ne!(observed, addon.source);
        let (name, source) = match backend {
            hir::backend::Backend::C => ("program.c", c.writer.text().to_owned()),
            hir::backend::Backend::Llvm => {
                let llvm = nts_codegen_llvm::emit(
                    &prepared.program,
                    nts_codegen_llvm::Platform::SYSV_X86_64,
                );
                assert!(llvm.diagnostics.is_empty(), "{:?}", llvm.diagnostics);
                ("program.ll", llvm.text)
            }
            hir::backend::Backend::Jvm => unreachable!("only native addon backends"),
        };
        execute(&root, &dir, &c, &observed, backend.name(), name, &source);
    }
}

fn execute(
    root: &Utf8Path,
    dir: &Utf8Path,
    c: &nts_codegen_c::Emitted,
    observed: &str,
    backend: &str,
    name: &str,
    source: &str,
) {
    let out = dir.join(backend);
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join(name), source).unwrap();
    std::fs::write(out.join("addon.c"), observed).unwrap();
    let mut sources = vec![
        out.join(name).into_std_path_buf(),
        out.join("addon.c").into_std_path_buf(),
    ];
    for file in c.support_files() {
        let path = file.write(out.as_std_path()).unwrap();
        if file.compiled {
            sources.push(path);
        }
    }
    let binary = out.join("probe.node");
    let built = Command::new("clang")
        .args([
            "-std=c11",
            "-O1",
            "-shared",
            "-fPIC",
            "-DNTS_PROVIDER_RC",
            "-DNTS_POISON",
            "-Wno-override-module",
            "-I",
        ])
        .arg(&out)
        .arg("-I")
        .arg(root.join("third_party/node/src"))
        .args(&sources)
        .args(["-lm", "-o"])
        .arg(&binary)
        .output_with_runtime_objects()
        .unwrap();
    assert!(
        built.status.success(),
        "{backend}: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    let ran = Command::new("node")
        .args(["-e", CLIENT])
        .arg(binary)
        .output()
        .unwrap();
    assert!(
        ran.status.success(),
        "{backend}: {} {}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout).trim(),
        "landing payload: balanced",
        "{backend}"
    );
}

const FAILURE: &str = r"
static int fail_error_conversion;
static napi_status fixture_create_error(napi_env env,napi_value code,napi_value message,napi_value *result) {
    if (fail_error_conversion) return napi_generic_failure;
    return napi_create_error(env,code,message,result);
}
#define napi_create_error fixture_create_error
static void nts_napi_throw(";

const LIVE: &str = r#"
#undef napi_create_error
static int foreign_references;
static void foreign_retain(void *value) { ++*(int *)value; }
static void foreign_release(void *value) { --*(int *)value; }
__attribute__((constructor)) static void register_foreign(void) {
    nts_handle_family_register(NTS_TAG_HANDLE_HOST, foreign_retain, foreign_release, "payload fixture");
}
static napi_value foreign_refs(napi_env env,napi_callback_info info) {
    (void)info;
    napi_value result;
    napi_create_int32(env,foreign_references,&result);
    return result;
}
static napi_value unsupported(napi_env env,napi_callback_info info) {
    (void)info;
    NtsLanding landing;
    if (setjmp(landing.frame) == 0) {
        nts_landing_push(&landing);
        ++foreign_references;
        nts_uncaught(nts_value_of_handle(&foreign_references,NTS_TAG_HANDLE_HOST),NULL);
    }
    nts_napi_raise(env,&landing);
    nts_landing_pop(&landing);
    return NULL;
}
static napi_value conversion_failure(napi_env env,napi_callback_info info) {
    fail_error_conversion = 1;
    napi_value result = unsupported(env,info);
    fail_error_conversion = 0;
    return result;
}
static napi_value live(napi_env env,napi_callback_info info) {
    (void)info;
    nts_collect_cycles();
    napi_value result;
    napi_create_double(env,(double)nts_live_bytes(),&result);
    return result;
}
NAPI_MODULE_INIT() {
    napi_value probe;
    napi_create_function(env,"live",NAPI_AUTO_LENGTH,live,NULL,&probe);
    napi_set_named_property(env,exports,"live",probe);
    napi_create_function(env,"unsupported",NAPI_AUTO_LENGTH,unsupported,NULL,&probe);
    napi_set_named_property(env,exports,"unsupported",probe);
    napi_create_function(env,"foreignRefs",NAPI_AUTO_LENGTH,foreign_refs,NULL,&probe);
    napi_set_named_property(env,exports,"foreignRefs",probe);
    napi_create_function(env,"conversionFailure",NAPI_AUTO_LENGTH,conversion_failure,NULL,&probe);
    napi_set_named_property(env,exports,"conversionFailure",probe);
"#;

const CLIENT: &str = r"
const assert=require('node:assert/strict');
const a=require(process.argv[1]);
const baseline=a.live();
assert.equal(baseline,0);
for(let n=0;n<100;n++) {
  const value='borrowed '+n;
  assert.equal(a.control(value),value);
  assert.equal(a.live(),baseline,'the return control releases its input');
  assert.throws(()=>a.borrowed(value),e=>e===value);
  assert.equal(a.live(),baseline,'the landing and argument cleanup each release their own reference');
  assert.throws(()=>a.fresh(n),e=>e==='thrown '+n);
  assert.equal(a.live(),baseline,'a temporary moves to the landing');
  assert.throws(()=>a.throwError(n),e=>e instanceof RangeError && e.message==='error '+n);
  assert.equal(a.live(),baseline,'the thrown object releases its message');
  assert.throws(()=>a.unsupported(),Error);
  assert.equal(a.foreignRefs(),0,'conversion releases a foreign payload through its family');
  assert.throws(()=>a.conversionFailure(),e=>e instanceof Error && e.message==='compiled code threw');
  assert.equal(a.foreignRefs(),0,'conversion failure releases a foreign payload through its family');
}
console.log('landing payload: balanced');
";
