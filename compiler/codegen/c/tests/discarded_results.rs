//! A call whose result is discarded is a bare call statement.
//!
//! The emitted C is compiled with `-Wunused-value` as an error, in both
//! memory lanes (#1422's strict policy). Each subject discards a result that
//! the backend converts where it is read, beside a control that differs only
//! in reading it:
//!
//! - an `await` whose value is unused: resuming reads the settled payload
//!   through `nts_promise_reference`, which hands back a header pointer the
//!   caller gives its class. The class was spelled into the call, so the
//!   discarded read was `(NtsObj_Box *)nts_promise_reference(p);`. The read
//!   is a borrow, so nothing is owed for it;
//! - a call through the dispatch table to a method returning an object
//!   (`c.inc();`): the table's entry returns a header pointer, cast to the
//!   static type's object. Without counting, nothing reads the discarded
//!   result and the cast stood alone; under `--rc` the result's release reads
//!   it, so it is assigned in both arms.
//!
//! The call itself still happens: each subject's C keeps it.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::runtime_objects::RuntimeObjects as _;
use crate::scratch;
use scratch::ScratchDir;

use nts_core::hir;
use nts_frontend_ts::Frontend;
use std::process::Command;

const PROMISE: &str = r"
class Box {
  constructor(public x: number) {}
}

async function load(n: number): Promise<Box> {
  return new Box(n);
}

export async function settle(n: number): Promise<number> {
  await load(n);
  return n;
}
";

const PROMISE_CONTROL: &str = r"
class Box {
  constructor(public x: number) {}
}

async function load(n: number): Promise<Box> {
  return new Box(n);
}

export async function settle(n: number): Promise<number> {
  return (await load(n)).x;
}
";

const VIRTUAL: &str = r"
class Counter {
  n = 0;
  inc(): Counter {
    this.n++;
    return this;
  }
}

class Twice extends Counter {
  inc(): Counter {
    this.n += 2;
    return this;
  }
}

export function make(k: number): Counter {
  return k > 0 ? new Twice() : new Counter();
}

export function bump(c: Counter): number {
  c.inc();
  return c.n;
}
";

const VIRTUAL_CONTROL: &str = r"
class Counter {
  n = 0;
  inc(): Counter {
    this.n++;
    return this;
  }
}

class Twice extends Counter {
  inc(): Counter {
    this.n += 2;
    return this;
  }
}

export function make(k: number): Counter {
  return k > 0 ? new Twice() : new Counter();
}

export function bump(c: Counter): number {
  return c.inc().n;
}
";

/// The benchmark build's warnings, every one an error, and the one a
/// discarded conversion raises named.
const STRICT: &[&str] = &[
    "-std=c11",
    "-O2",
    "-Wall",
    "-Wextra",
    "-Werror",
    "-Wunused-value",
];

const LANES: [hir::Memory; 2] = [hir::Memory::NoGc, hir::Memory::ReferenceCounting];

/// The program's C in `provider`'s lane, every body emitted and compiled
/// under [`STRICT`]: the text, or clang's diagnostics.
fn strict_c(source: &str, provider: hir::Memory, label: &str) -> Result<String, String> {
    assert!(
        Command::new("clang").arg("--version").output().is_ok(),
        "clang is required for this compiler guard"
    );
    let dir = ScratchDir::in_target(label);
    let fixture_config = crate::repo_input::file("tsconfig.fixtures.json");
    // A bare "tsconfig.json" literal here would name this crate's own.
    let config = dir.join("discarded.tsconfig.json");
    std::fs::write(
        &config,
        format!(
            "{{\"extends\":\"{}\",\"files\":[\"main.ts\"]}}",
            fixture_config.display()
        ),
    )
    .unwrap();
    std::fs::write(dir.join("main.ts"), source).unwrap();
    let snapshot = Frontend::new(dir.as_path())
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&config)
        .unwrap();
    assert!(!snapshot.has_errors(), "fixture must typecheck");
    let options = hir::Options {
        provider,
        ..hir::Options::new(hir::backend::Backend::C, hir::EntryUnwind::Terminal)
    };
    let prepared = hir::prepare_with(&snapshot, &options).unwrap();
    let emitted = nts_codegen_c::emit(&prepared.program, hir::native::NativeAbi::LP64);
    let text = emitted.writer.text().to_owned();
    assert!(
        emitted.is_complete(),
        "{provider:?}: every body is emitted:\n{text}"
    );
    std::fs::write(dir.join("program.c"), &text).unwrap();
    for file in emitted.support_files() {
        file.write(dir.as_std_path()).unwrap();
    }
    let mut command = Command::new("clang");
    command
        .current_dir(&dir)
        .args(STRICT)
        .args(["-I.", "-c", "program.c", "-o", "program.o"]);
    if provider == hir::Memory::ReferenceCounting {
        command.arg("-DNTS_PROVIDER_RC");
    }
    let compiled = command.output_with_runtime_objects().unwrap();
    if compiled.status.success() {
        Ok(text)
    } else {
        Err(String::from_utf8_lossy(&compiled.stderr).into_owned())
    }
}

fn compiles_strictly(source: &str, provider: hir::Memory, label: &str) -> String {
    strict_c(source, provider, label).unwrap_or_else(|diagnostics| {
        panic!("{provider:?}: the emitted C compiles with -Wunused-value an error:\n{diagnostics}")
    })
}

#[test]
fn a_discarded_promise_payload_is_read_without_a_conversion() {
    for provider in LANES {
        let text = compiles_strictly(PROMISE, provider, "discarded-promise");
        assert!(
            text.contains("nts_promise_reference("),
            "{provider:?}: the resumed frame still reads the payload:\n{text}"
        );
    }
}

#[test]
fn a_read_promise_payload_keeps_its_conversion() {
    for provider in LANES {
        let text = compiles_strictly(PROMISE_CONTROL, provider, "read-promise");
        assert!(
            text.contains("(NtsObj_Box *)nts_promise_reference("),
            "{provider:?}: the read payload is given its class:\n{text}"
        );
    }
}

#[test]
fn a_discarded_dispatched_result_is_called_without_a_conversion() {
    for provider in LANES {
        let text = compiles_strictly(VIRTUAL, provider, "discarded-dispatch");
        assert!(
            text.contains("->header.descriptor->methods["),
            "{provider:?}: the method is still dispatched:\n{text}"
        );
    }
}

#[test]
fn a_read_dispatched_result_keeps_its_conversion() {
    for provider in LANES {
        let text = compiles_strictly(VIRTUAL_CONTROL, provider, "read-dispatch");
        assert!(
            text.contains("(NtsObj_Counter *)(("),
            "{provider:?}: the read result is given its class:\n{text}"
        );
    }
}
