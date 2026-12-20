//! What a native module is built into, which decides who may enter it first.

/// What a native module is built into.
///
/// A [`Product::Program`]'s `main`, or the host that loads it, calls its
/// evaluation and its functions after every load-time constructor has run, the
/// runtime's included. A [`Product::Library`] is entered by its consumer, which
/// can call an export from a constructor of its own before the library's
/// constructors or the runtime's have run (on Mach-O the link order decides),
/// and from as many threads as it likes. So a library evaluates its module at
/// load itself, and every function it exports starts with the product's entry
/// when it has a [`START`]: an acquire load of the runtime's [`STATE`] and a
/// branch predicted [`READY`], with a call to the [`START`] when it is not. A
/// program's functions pay for no such entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Product {
    /// An executable, an addon or a bare emission: its host calls in after
    /// load.
    Program,
    /// A shared or static library, which its consumer enters directly.
    Library,
}

impl Product {
    /// Whether the product's exports enter through its [`START`]: a library's
    /// do when it calls a runtime helper
    /// (`nts_core::hir::runtime::uses_runtime_helper`). Every hash is taken
    /// inside a helper, so an export that can reach none needs neither the
    /// key nor the table before the product's constructors have run. Such a
    /// library still needs the runtime if an export takes a `string`: its
    /// entry names [`ADOPT`] (whose foreign path calls [`ADOPT_FOREIGN`]) and
    /// its exits `nts_release`, neither of which hashes. A library that names
    /// neither links without the runtime.
    #[must_use]
    pub fn enters(self, uses_runtime_helper: bool) -> bool {
        self == Product::Library && uses_runtime_helper
    }

    /// Whether the product has a [`START`]: whenever it has literals, whose
    /// table only the start installs, and whenever its exports enter through
    /// it ([`Product::enters`]). A program's code runs after every
    /// constructor, the runtime's included, so the runtime's own constructor
    /// draws its key.
    #[must_use]
    pub fn starts(self, literal_count: usize, uses_runtime_helper: bool) -> bool {
        literal_count > 0 || self.enters(uses_runtime_helper)
    }
}

/// The product's start, one function per product: a call to the runtime's
/// `nts_program_start` with the product's static-string hash table, or with
/// none when it has no literals. The runtime establishes the product's state
/// once per process however many threads call it at once -- the process key,
/// then the table, then [`READY`] -- so the start itself holds no state and
/// tests nothing. Its first constructor
/// ([`crate::constructors::PRODUCT_START`]) calls it, and so does a library's
/// export that does not find the product ready.
pub const START: &str = "__nts_product_start";

/// The runtime's state for the product it serves: unstarted, starting while
/// `nts_program_start` runs the one start, then [`READY`] once the key and the
/// table are established, which it sets last with a release store. An
/// export's entry reads it with an acquire load, so a thread that finds it
/// ready reads all of that state.
pub const STATE: &str = "nts_product_state";

/// [`STATE`]'s ready value: the C header's `NTS_PRODUCT_READY`, which the C
/// backend's entry asserts it equals.
pub const READY: u8 = 2;

/// The runtime's inline test an export applies to each string a host hands
/// it (`nts_string_adopt`): nothing, and no call, for its own runtime's
/// string, and for another's a copy its own runtime owns, made by the cold
/// [`ADOPT_FOREIGN`]. Each native library carries a runtime of its
/// own and a string crosses the C ABI as `NtsString *`, so a host can pass
/// one library's string to another's export; what a string keeps -- its hash
/// under its runtime's key, a literal's index into its runtime's table, its
/// count -- is its own runtime's, and a managed reference never crosses
/// between two runtimes.
pub const ADOPT: &str = "nts_string_adopt";

/// The cold, out-of-line half of [`ADOPT`]: the copy of another runtime's
/// string. The C backend reaches it through the header's inline test; the
/// LLVM backend emits that test (the descriptor against the runtime's two
/// string descriptors) and calls this only when it fails.
pub const ADOPT_FOREIGN: &str = "nts_string_adopt_foreign";

impl Product {
    /// The parameters `func` adopts ([`ADOPT`]) when it is `public`: in a
    /// library, every `string` parameter its body names, by the value that
    /// names it. The export releases each copy on every way out. A program's
    /// functions are entered by its own code, and adopt nothing.
    #[must_use]
    pub fn adopted(self, func: &nts_core::hir::Func, public: bool) -> Vec<nts_core::hir::ValueId> {
        use nts_core::hir::{HirType, ManagedType, OpKind, ValueId};
        if self != Product::Library || !public {
            return Vec::new();
        }
        func.params
            .iter()
            .enumerate()
            .filter(|(_, param)| param.ty == HirType::Managed(ManagedType::String))
            .filter_map(|(at, _)| {
                func.values
                    .iter()
                    .position(|op| matches!(op.kind, OpKind::Param(slot) if slot as usize == at))
                    .and_then(|index| u32::try_from(index).ok())
                    .map(ValueId)
            })
            .collect()
    }
}
