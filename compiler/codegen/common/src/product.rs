//! What a native module is built into, which decides who may enter it first.

/// What a native module is built into.
///
/// A [`Product::Program`]'s `main`, or the host that loads it, calls its
/// evaluation and its functions after every load-time constructor has run, the
/// runtime's included. A [`Product::Library`] is entered by its consumer, which
/// can call an export from a constructor of its own before the library's
/// constructors or the runtime's have run (on Mach-O the link order decides).
/// So a library evaluates its module at load itself, and every function it
/// exports starts with the runtime's host entry (`nts_host_entry`), which
/// draws the process hash key unless it is drawn. A program's functions pay
/// for no such entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Product {
    /// An executable, an addon or a bare emission: its host calls in after
    /// load.
    Program,
    /// A shared or static library, which its consumer enters directly.
    Library,
}
