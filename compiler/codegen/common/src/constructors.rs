//! The priorities of the load-time constructors a native program runs before
//! `main`, shared by the C and LLVM backends so both order them alike.
//!
//! A lower priority runs first, and a priority is the only order a module can
//! rely on: constructors at one priority run in an order no object format
//! promises (LLVM's `llvm.global_ctors` leaves it undefined). The runtime's
//! own constructors come first: its CPU check at 101 and its process hash key
//! at 102 (`runtime/c/nts_runtime.c`).

/// The program's static-string hash table, handed to the runtime after the
/// process key is drawn and before any code that can hash a literal.
pub const STATIC_HASHES: u32 = 103;

/// The registrars of the classes a program defines over a host's
/// (Objective-C, COM). Before [`EVALUATION`], which can construct one.
pub const REGISTRARS: u32 = 65534;

/// A library's module evaluation, which runs at load because its consumer has
/// no call to make, and anything else with no order to keep: the default
/// priority, last.
pub const EVALUATION: u32 = 65535;

// The order the priorities exist to give.
const _: () = assert!(STATIC_HASHES < REGISTRARS && REGISTRARS < EVALUATION);
