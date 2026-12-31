//! The decisions every backend would otherwise make separately.
//!
//! # Why this crate exists
//!
//! The risk in a multi-backend compiler is not ugly emitters — it is two of them
//! answering one question differently. The proof of concept measured that:
//! record 0004 found two backends spelling one predicate two ways, and the cost
//! was a divergence only a differential test caught.
//!
//! So the shared work lives here and the emitters get none of it. Block order,
//! SSA destruction, and storage assignment are decided once, and a C or JVM
//! emitter downstream is a printer with no choices left to make.
//!
//! LLVM is the exception by construction rather than by special case: it is an
//! SSA IR, so it consumes the block order and skips the destruction, mapping
//! block parameters onto phi nodes directly.

pub mod backend;
pub mod destruct;
pub mod source_symbols;
pub mod symbols;
pub mod writer;

pub use backend::{Backend, UnknownBackend};
pub use destruct::{Copy, edge_copies};
pub use nts_core::hir::linearize::block_order;
pub use writer::CodeWriter;

pub mod abi;
pub mod com;
pub mod compile_flags;
pub mod constructors;
pub mod counting;
pub mod emission_reach;
pub mod gobject;
pub mod key_names;
pub mod literals;
pub mod native;
pub mod native_symbols;
pub mod objc;
pub mod optional;
pub mod product;
pub mod provider;
pub mod publication;
pub mod regexp;
pub mod release;
pub mod string_concat;
pub mod string_hash;

pub mod callback_abi;

pub mod entry_parameters;

#[cfg(test)]
#[path = "../../../test-support/scratch.rs"]
mod scratch;
