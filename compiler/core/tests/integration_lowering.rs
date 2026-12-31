// Case ownership is checked by tooling/gate/test-layout.ts.
// Add a case module here; Cargo never discovers one binary per file.

#[path = "support/repo_input.rs"]
mod repo_input;

#[path = "../../test-support/scratch.rs"]
mod scratch;

#[path = "destructuring_reference.rs"]
mod destructuring_reference;

#[path = "enclosing_writes.rs"]
mod enclosing_writes;

#[path = "hir_lowering.rs"]
mod hir_lowering;

#[path = "initialization.rs"]
mod initialization;

#[path = "printed.rs"]
mod printed;

#[path = "raw_preparation.rs"]
mod raw_preparation;

#[path = "regexp_literals.rs"]
mod regexp_literals;

#[path = "resumption_refusals.rs"]
mod resumption_refusals;

#[path = "runtime_helper_use.rs"]
mod runtime_helper_use;

#[path = "unreached_members.rs"]
mod unreached_members;
