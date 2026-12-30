// Case ownership is checked by tooling/gate/test-layout.ts.
// Add a case module here; Cargo never discovers one binary per file.

#[path = "published_consuming.rs"]
mod published_consuming;

#[path = "../../../test-support/scratch.rs"]
mod scratch;

#[path = "../../../test-support/runtime_objects.rs"]
mod runtime_objects;

#[path = "../../../test-support/bounded_run.rs"]
mod bounded_run;

#[path = "../../../test-support/c_source.rs"]
mod c_source;

#[path = "bounded_run_outcomes.rs"]
mod bounded_run_outcomes;

#[path = "support/node_deps.rs"]
mod node_deps;

#[path = "support/repo_input.rs"]
mod repo_input;

#[path = "../../common/test-support/c_symbols.rs"]
mod c_symbols;

#[path = "../../common/test-support/c_function_symbol.rs"]
mod c_function_symbol;

#[path = "../../common/test-support/c_cold_regions.rs"]
mod c_cold_regions;

#[path = "bitwise.rs"]
mod bitwise;

#[path = "class_factories.rs"]
mod class_factories;

#[path = "class_tests.rs"]
mod class_tests;

#[path = "cold_regions.rs"]
mod cold_regions;

#[path = "com.rs"]
mod com;

#[path = "com_failure.rs"]
mod com_failure;

#[path = "com_output_kinds.rs"]
mod com_output_kinds;

#[path = "com_status.rs"]
mod com_status;

#[path = "discarded_results.rs"]
mod discarded_results;

#[path = "dispatch_abi.rs"]
mod dispatch_abi;

#[path = "entry_publication.rs"]
mod entry_publication;

#[path = "entry_role_intersections.rs"]
mod entry_role_intersections;

#[path = "execute.rs"]
mod execute;

#[path = "export_kinds.rs"]
mod export_kinds;

#[path = "external_erased_fields.rs"]
mod external_erased_fields;

#[path = "foreign_callback_overloads.rs"]
mod foreign_callback_overloads;

#[path = "foreign_window.rs"]
mod foreign_window;

#[path = "header.rs"]
mod header;

#[path = "library_adoption.rs"]
mod library_adoption;

#[path = "native.rs"]
mod native;

#[path = "objc.rs"]
mod objc;

#[path = "ownership.rs"]
mod ownership;

#[path = "possibly_undefined.rs"]
mod possibly_undefined;

#[path = "published_empty.rs"]
mod published_empty;

#[path = "refused_names.rs"]
mod refused_names;

#[path = "remainder.rs"]
mod remainder;

#[path = "runtime_allocations.rs"]
mod runtime_allocations;

#[path = "runtime_checkpoint.rs"]
mod runtime_checkpoint;

#[path = "runtime_effects.rs"]
mod runtime_effects;

#[path = "runtime_sabotage.rs"]
mod runtime_sabotage;

#[path = "runtime_storage.rs"]
mod runtime_storage;

#[path = "runtime_visibility.rs"]
mod runtime_visibility;

#[path = "shared_runtime_objects.rs"]
mod shared_runtime_objects;

#[path = "tag_range.rs"]
mod tag_range;

#[path = "unread_declarations.rs"]
mod unread_declarations;

#[path = "value_publication.rs"]
mod value_publication;
