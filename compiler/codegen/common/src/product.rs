//! What a native module is built into, which decides who may enter it first.

/// What a native module is built into.
///
/// A [`Product::Program`]'s `main`, or the host that loads it, calls its
/// evaluation and its functions after every load-time constructor has run, the
/// runtime's included. A [`Product::Library`] is entered by its consumer, which
/// can call an export from a constructor of its own before the library's
/// constructors or the runtime's have run (on Mach-O the link order decides).
/// So a library evaluates its module at load itself, and every function it
/// exports starts with the product's entry: a relaxed load of [`READY`] and a
/// branch predicted taken, with a call to the product's [`START`] when it is
/// not. A program's functions pay for no such entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Product {
    /// An executable, an addon or a bare emission: its host calls in after
    /// load.
    Program,
    /// A shared or static library, which its consumer enters directly.
    Library,
}

/// The product's start, one function per product and the only place its
/// state is established: the process hash key, then its static-string hash
/// table (`nts_program_start` with the product's table, or with none when it
/// has no literals). Its first constructor
/// ([`crate::constructors::PRODUCT_START`]) calls it, a program's only when it
/// has literals; a library's, which always has one, is also what its exports'
/// entry calls when [`READY`] is clear. A library's start runs once: it does
/// nothing when [`READY`] is set, and sets it last.
pub const START: &str = "__nts_product_start";

/// A library's readiness, private to the product: nonzero once its [`START`]
/// has established all of its state. The entry reads it with a relaxed load;
/// the start sets it with a release store.
pub const READY: &str = "__nts_product_ready";
