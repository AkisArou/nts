// Case ownership is checked by tooling/gate/test-layout.ts.
// Add a case module here; Cargo never discovers one binary per file.

#[path = "published_consuming.rs"]
mod published_consuming;

#[path = "support/repo_input.rs"]
mod repo_input;

#[path = "../../../test-support/scratch.rs"]
mod scratch;

#[path = "../../../test-support/runtime_objects.rs"]
mod runtime_objects;

#[path = "../../../test-support/bounded_run.rs"]
mod bounded_run;

#[path = "../../../test-support/uncaught_text.rs"]
mod uncaught_text;

#[path = "../../common/test-support/c_symbols.rs"]
mod c_symbols;

#[path = "../../common/test-support/c_function_symbol.rs"]
mod c_function_symbol;

#[path = "../../common/test-support/c_cold_regions.rs"]
mod c_cold_regions;

#[path = "agrees_with_c.rs"]
mod agrees_with_c;

#[path = "../../../test-support/string_limit_escapes.rs"]
mod string_limit_escapes;

#[path = "string_limit.rs"]
mod string_limit;

#[path = "by_value.rs"]
mod by_value;

#[path = "callback_abi.rs"]
mod callback_abi;

#[path = "callback_result_ownership.rs"]
mod callback_result_ownership;

#[path = "class_factories.rs"]
mod class_factories;

#[path = "clz32.rs"]
mod clz32;

#[path = "com_classes.rs"]
mod com_classes;

#[path = "container_contents.rs"]
mod container_contents;

#[path = "count_free_sort.rs"]
mod count_free_sort;

#[path = "entry_parameter_roles.rs"]
mod entry_parameter_roles;

#[path = "entry_tail_ownership.rs"]
mod entry_tail_ownership;

#[path = "exported_closure_values.rs"]
mod exported_closure_values;

#[path = "literal_assertions.rs"]
mod literal_assertions;

#[path = "literal_data.rs"]
mod literal_data;

#[path = "native.rs"]
mod native;

#[path = "objc_arc.rs"]
mod objc_arc;

#[path = "optimizations_hold.rs"]
mod optimizations_hold;

#[path = "possibly_undefined.rs"]
mod possibly_undefined;

#[path = "proved_int32_accumulators.rs"]
mod proved_int32_accumulators;

#[path = "provides.rs"]
mod provides;

#[path = "refused_names.rs"]
mod refused_names;

#[path = "rounding_width.rs"]
mod rounding_width;

#[path = "runtime_abi.rs"]
mod runtime_abi;

#[path = "runtime_calls.rs"]
mod runtime_calls;

#[path = "signatures.rs"]
mod signatures;

#[path = "store_cycle_roots.rs"]
mod store_cycle_roots;

#[path = "task_receiver_roles.rs"]
mod task_receiver_roles;

#[path = "tbaa_tree.rs"]
mod tbaa_tree;

#[path = "typed_release.rs"]
mod typed_release;

#[path = "view_constants.rs"]
mod view_constants;

#[path = "../../../test-support/landing_payload.rs"]
mod landing_payload_source;
