//! The priorities of the load-time constructors a native program runs before
//! `main`, shared by the C and LLVM backends so both order them alike.
//!
//! A lower priority runs first, and a priority is the only order a module can
//! rely on: constructors at one priority run in an order no object format
//! promises (LLVM's `llvm.global_ctors` leaves it undefined). The runtime's
//! own constructors come first: its CPU check at 101 and its process hash key
//! at 102 (`runtime/c/nts_runtime_part_string_hash.h`, included by
//! `nts_runtime.c`).
//!
//! A priority orders constructors only as far as the object format keeps it:
//! ELF and COFF across a whole link, Mach-O only within one object, where a
//! consumer's link can place the runtime's object after the program's. So
//! nothing a module needs from the runtime before its code runs rides on the
//! runtime's priorities: the module establishes it itself from its first
//! constructor ([`PRODUCT_START`]), and a library's every export, its
//! evaluation at load included, enters through the product's start when it
//! has not run ([`crate::product::START`]).

/// The product's start ([`crate::product::START`]): the process key, drawn
/// unless the runtime already has, then the product's static-string hash
/// table. First of the module's own constructors; a program lists it only
/// when it has literals.
pub const PRODUCT_START: u32 = 103;

/// The registrars of the classes a program defines over a host's
/// (Objective-C, COM). Before [`EVALUATION`], which can construct one.
pub const REGISTRARS: u32 = 65534;

/// A library's module evaluation, which runs at load because its consumer has
/// no call to make, and anything else with no order to keep: the default
/// priority, last.
pub const EVALUATION: u32 = 65535;

// The order the priorities exist to give.
const _: () = assert!(PRODUCT_START < REGISTRARS && REGISTRARS < EVALUATION);
