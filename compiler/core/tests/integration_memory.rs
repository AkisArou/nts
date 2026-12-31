// Case ownership is checked by tooling/gate/test-layout.ts.
// Add a case module here; Cargo never discovers one binary per file.

#[path = "closed_pairs.rs"]
mod closed_pairs;

#[path = "support/repo_input.rs"]
mod repo_input;

#[path = "../../test-support/scratch.rs"]
mod scratch;

#[path = "allocation_placement.rs"]
mod allocation_placement;

#[path = "cohort_sites.rs"]
mod cohort_sites;

#[path = "collection_contents.rs"]
mod collection_contents;

#[path = "counting_moves.rs"]
mod counting_moves;

#[path = "host_gc.rs"]
mod host_gc;

#[path = "identity_forwarding.rs"]
mod identity_forwarding;

#[path = "memory_analysis.rs"]
mod memory_analysis;

#[path = "memory_safety.rs"]
mod memory_safety;

#[path = "moved_slots.rs"]
mod moved_slots;

#[path = "null_slots.rs"]
mod null_slots;

#[path = "placement_sites.rs"]
mod placement_sites;

#[path = "promise_payload_is_borrowed.rs"]
mod promise_payload_is_borrowed;

#[path = "published_consuming_entries.rs"]
mod published_consuming_entries;

#[path = "region_sites.rs"]
mod region_sites;

#[path = "table_write_borrows.rs"]
mod table_write_borrows;

#[path = "taken_slots.rs"]
mod taken_slots;

#[path = "written_storage.rs"]
mod written_storage;
