// Case ownership is checked by tooling/gate/test-layout.ts.
// Add a case module here; Cargo never discovers one binary per file.

#[path = "../../test-support/scratch.rs"]
mod scratch;

#[path = "support/repo_input.rs"]
mod repo_input;

#[path = "callback_index.rs"]
mod callback_index;

#[path = "collection_claims.rs"]
mod collection_claims;

#[path = "length_bound.rs"]
mod length_bound;

#[path = "present_entries.rs"]
mod present_entries;

#[path = "table_entries.rs"]
mod table_entries;

#[path = "table_for_each.rs"]
mod table_for_each;

#[path = "table_kinds.rs"]
mod table_kinds;

#[path = "table_reads.rs"]
mod table_reads;

#[path = "widened_map_values.rs"]
mod widened_map_values;
