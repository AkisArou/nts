//! Mount the shared repository input owner for the LLVM backend's harness.

const REPO_INPUT_MANIFEST_DEPTH: usize = 3;
#[path = "../../../../test-support/repo_input.rs"]
mod owner;

#[allow(unused_imports)] // A harness can use only the input forms it needs.
pub(crate) use owner::{directory, file, project};
