//! Mount the shared repository input owner for the CLI integration harness.

const REPO_INPUT_MANIFEST_DEPTH: usize = 2;
#[path = "../../../compiler/test-support/repo_input.rs"]
mod owner;

pub(crate) use owner::{directory, file, project};
