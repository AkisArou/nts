//! Emitting C from HIR.
//!
//! # A printer, not a decision-maker
//!
//! Block order and the copies a block-parameter edge implies are decided in
//! `nts-codegen-common`, so nothing here chooses anything a JVM emitter would
//! have to choose again. What is left is spelling.
//!
//! # Refused, not approximated
//!
//! A function this backend cannot spell is refused with a diagnostic and named
//! in `Emitted::refused`, and every body that calls it directly is dropped with
//! it (`drop_orphaned_bodies`). Rather than emit plausible C and pretend, the
//! failure has to be visible.

mod calls;
mod com;
mod concat;
mod context;
mod descriptors;
mod dispatch_abi;
mod fields;
mod functions;
mod globals;
mod gobject;
mod header;
mod launcher;
mod layouts;
mod literal_data;
mod literals;
mod memory;
mod native;
mod native_memory;
mod normalize_tables;
mod notices;
mod objc;
mod operations;
mod operators;
mod optional;
mod program;
mod regexp;
mod support;
mod types;
mod unicode_tables;

#[cfg(test)]
mod tests;

/// The C ABI of program-owned entry points, also read by native consumers.
pub use dispatch_abi::{PhysicalEntry, PhysicalValue, Plan as EntryAbi, PublishedEntries};
pub use fields::object_field_name;
pub use launcher::{MainShape, main_for, standalone_main, standalone_main_in_glib};
pub use nts_codegen_common::product::Product;
pub use nts_codegen_common::publication::{class_instance_name, object_type_name};
pub use nts_codegen_common::symbols::{c_global, c_identifier, c_member};
pub use program::{
    Emitted, emit, emit_planned, emit_planned_for_census, leaves_the_program_inconsistent,
};
pub use support::{
    CF_HOST_HEADER, CF_HOST_HEADER_NAME, CF_HOST_SOURCE, CF_HOST_SOURCE_NAME,
    CLOSED_PAIR_RUNTIME_SOURCE, CLOSED_PAIR_RUNTIME_SOURCE_NAME, Casing, FFC_HEADER,
    FFC_HEADER_NAME, GLIB_HOST_HEADER, GLIB_HOST_HEADER_NAME, GLIB_HOST_SOURCE,
    GLIB_HOST_SOURCE_NAME, GOBJECT_HEADER, GOBJECT_HEADER_NAME, GOBJECT_SOURCE,
    GOBJECT_SOURCE_NAME, GTK_HEADER, GTK_HEADER_NAME, GTK_SOURCE, GTK_SOURCE_NAME, JSON_SOURCE,
    JSON_SOURCE_NAME, LoopHost, NATIVE_WITNESS_NAME, NORMALIZE_SOURCE, NORMALIZE_SOURCE_NAME,
    Normalization, RUNTIME_HEADER, RUNTIME_HEADER_NAME, RUNTIME_SOURCE, RUNTIME_SOURCE_NAME,
    STRING_VIEW_HEADER, STRING_VIEW_HEADER_NAME, Support, TABLE_PROTOTYPE_HEADER,
    TABLE_PROTOTYPE_HEADER_NAME, TABLE_PROTOTYPE_SOURCE, TABLE_PROTOTYPE_SOURCE_NAME,
    UNICODE_HEADER, UNICODE_HEADER_NAME, UNICODE_SOURCE, UNICODE_SOURCE_NAME, UV_HOST_HEADER,
    UV_HOST_HEADER_NAME, UV_HOST_SOURCE, UV_HOST_SOURCE_NAME, UnicodeNeeds, WIN_HOST_HEADER,
    WIN_HOST_HEADER_NAME, WIN_HOST_SOURCE, WIN_HOST_SOURCE_NAME, WINRT_SOURCE, WINRT_SOURCE_NAME,
    ZMIJ_HEADER, ZMIJ_HEADER_NAME, ZMIJ_SOURCE, ZMIJ_SOURCE_NAME, every_support_name, reaches_json,
    reaches_table_prototype, runtime_source, support_files,
};

#[cfg(test)]
use calls::{ERASES_CLASS, erases_class, erases_result};
use calls::{native_column, virtual_signature};
use context::{Context, Emission, HelperName};
use fields::c_member_at;
use functions::{FrameSlots, format_signature, signature, value_name};
use layouts::layout_of;
use literals::c_string;
#[cfg(test)]
use literals::integer_literal;
use native::{Spelling, native_function_type, native_prototype};
use nts_codegen_common::CodeWriter;
use nts_core::hir::{Func, HirType, ManagedType, OpKind, ValueId};
use nts_diagnostics::Diagnostic;
use nts_semantic_schema::Origin;
use types::{c_type_of, return_c_type};
