//! Building a method body, one instruction at a time, with its provenance.
//!
//! # Provenance is structural, not remembered
//!
//! `nts-codegen-common`'s `CodeWriter` makes it impossible to emit a line of C
//! without saying where it came from, on the argument that a writer which
//! *offers* a "record an origin" call gets it right exactly as often as
//! somebody remembers to make it. The same argument holds one representation
//! down, so here too there is no way to add an instruction without an
//! [`Origin`], and the offset-to-origin map is produced by the same call that
//! produces the bytes.
//!
//! `LineNumberTable` is a projection of that map rather than a thing built
//! separately and hoped to agree, and an SMAP stratum or a debug sidecar
//! would be too; neither is written yet.
//!
//! # Errors are recorded, not returned
//!
//! An emitter makes thousands of these calls and any one of them can meet a
//! limit the class file format has and C does not -- a constant pool past
//! 65,535 entries, a method past 65,534 bytes, a branch past a signed 16-bit
//! offset. Returning a `Result` from every instruction would put a `?` on every
//! line to report a condition that ends this method however it is reported. So
//! the first error is kept and [`Code::finish`] reports it, which is the same
//! shape as the C backend building each body speculatively and keeping it only
//! on success.

use nts_semantic_schema::Origin;

use crate::descriptor;
use crate::frames::VType;
use crate::insn::{self, Compare, Kind};
use crate::pool::Pool;

/// A branch destination. Created before it is placed, because a forward jump
/// names a block that has not been emitted yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Label(u32);

/// Why a method body could not be built.
///
/// Every variant is a limit of the class file format rather than a defect in
/// the program, and every one of them ends as a refusal naming the function --
/// never a half-written method.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Past 65,535 constant pool entries. One class per module rather than one
    /// per program is the fix, and it is a real one for a large program.
    PoolOverflow,
    /// An opaque class attribute exceeds its unsigned 32-bit length field.
    AttributeTooLong(usize),
    /// A class has more attributes than its unsigned 16-bit count can carry.
    TooManyAttributes(usize),
    /// The writer was asked to publish the same class attribute twice.
    DuplicateAttribute(String),
    /// Past 65,534 bytes of code in one method.
    CodeTooLong(usize),
    /// A branch further than a signed 16-bit offset reaches.
    BranchOutOfRange { at: u16, distance: i64 },
    /// A label was branched to and never placed -- an emitter bug, not a
    /// program's.
    UnboundLabel,
    /// More than 65,535 local slots.
    TooManyLocals(u32),
    /// A block boundary was reached with something still on the operand stack.
    ///
    /// This is the invariant the whole `StackMapTable` design rests on, so it
    /// is checked rather than assumed: if it ever fails, the frames would be
    /// wrong and the class would be rejected far from the cause.
    StackNotEmptyAtLabel { at: u16, depth: i32 },
    /// More was popped than was pushed. Always an emitter bug.
    StackUnderflow { at: u16 },
    /// A descriptor the emitter built and cannot read back.
    BadDescriptor(String),
    /// Two members of one class share a name *and* a descriptor, which JVMS
    /// 4.6 forbids and the JVM reports as `ClassFormatError: Duplicate method
    /// name "m" with signature "()V"` at **load**, far from whatever built it.
    ///
    /// Checked here because this emitter has several independent reasons to
    /// add a member -- a dispatch forwarder, an `nts.rt` interface's method, a
    /// presence reader, a constructor -- and none of them can see the others.
    /// On 2026-09-12 an async generator frame got `resume()V` twice, once from
    /// `NtsResumable` and once from its own dispatch slot, and it surfaced as
    /// seventeen aborts rather than a diagnostic.
    ///
    /// Fields and methods are separate member tables, so a field and a method
    /// of one name are legal and are not this.
    DuplicateMember {
        kind: &'static str,
        name: String,
        descriptor: String,
    },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PoolOverflow => write!(f, "the constant pool exceeded 65,535 entries"),
            Self::AttributeTooLong(bytes) => write!(
                f,
                "a class attribute of {bytes} bytes exceeds its 32-bit length"
            ),
            Self::TooManyAttributes(count) => write!(
                f,
                "{count} class attributes exceed the 65,535-attribute limit"
            ),
            Self::DuplicateAttribute(name) => write!(f, "duplicate class attribute `{name}`"),
            Self::CodeTooLong(bytes) => {
                write!(
                    f,
                    "a method body of {bytes} bytes exceeds the 65,534-byte limit"
                )
            }
            Self::BranchOutOfRange { at, distance } => {
                write!(
                    f,
                    "a branch at {at} reaches {distance} bytes, past a 16-bit offset"
                )
            }
            Self::UnboundLabel => write!(f, "a branch names a block that was never emitted"),
            Self::DuplicateMember {
                kind,
                name,
                descriptor,
            } => write!(
                f,
                "this class declares the {kind} `{name}{descriptor}` twice, which the JVM \
                 refuses at load as a duplicate member"
            ),
            Self::TooManyLocals(slots) => {
                write!(
                    f,
                    "{slots} local slots exceeds the 65,535 the format allows"
                )
            }
            Self::StackNotEmptyAtLabel { at, depth } => {
                write!(
                    f,
                    "the operand stack held {depth} words at the block starting at {at}"
                )
            }
            Self::StackUnderflow { at } => write!(f, "the operand stack underflowed at {at}"),
            Self::BadDescriptor(text) => write!(f, "malformed descriptor `{text}`"),
        }
    }
}

#[derive(Debug)]
struct Fixup {
    /// Where the branch instruction starts -- offsets are relative to this,
    /// not to the operand.
    from: u16,
    /// Where the signed branch operand sits.
    operand: u16,
    label: Label,
    wide: bool,
}

/// A finished method body, and everything the `Code` attribute needs.
///
/// One `exception_table` row: the range it guards, where control goes, and
/// what it catches.
///
/// Offsets rather than labels, because this is the resolved form -- the builder
/// holds labels and `Code::finish` turns them into these.
#[derive(Debug, Clone)]
pub struct Handler {
    pub start: u16,
    pub end: u16,
    pub target: u16,
    /// The binary name of the caught class.
    pub catch_type: String,
}

/// A handler before its labels are placed.
#[derive(Debug)]
struct PendingHandler {
    start: Label,
    end: Label,
    target: Label,
    catch_type: String,
}

/// `Clone` because a covariant override needs the *same* body under a second
/// descriptor -- a bridge method is byte-for-byte the forwarder it stands in
/// front of, and rebuilding it would be two chances to emit one thing.
#[derive(Debug, Clone)]
pub struct Body {
    pub max_stack: u16,
    pub max_locals: u16,
    pub code: Vec<u8>,
    /// One entry per instruction, in offset order.
    pub origins: Vec<(u16, Origin)>,
    /// Offsets needing a stack map frame: every block boundary.
    pub frame_offsets: Vec<u16>,
    /// The slot table, as verification entries.
    pub locals: Vec<VType>,
    /// The `exception_table`, in the order the handlers were declared -- which
    /// is the order the JVM searches, so it is not sorted.
    pub handlers: Vec<Handler>,
    /// Handler entry offsets and what the JVM will have pushed there. Separate
    /// from `frame_offsets` because these are the only frames whose operand
    /// stack is not empty.
    pub handler_frames: Vec<(u16, VType)>,
}

/// A method body under construction.
#[derive(Debug)]
pub struct Code {
    bytes: Vec<u8>,
    origins: Vec<(u16, Origin)>,
    labels: Vec<Option<u16>>,
    fixups: Vec<Fixup>,
    frame_offsets: Vec<u16>,
    handlers: Vec<PendingHandler>,
    handler_frames: Vec<(u16, VType)>,
    locals: Vec<VType>,
    max_locals: u16,
    stack: i32,
    max_stack: i32,
    error: Option<Error>,
}

impl Code {
    /// `locals` is the slot table as verification entries in slot order, with a
    /// wide kind contributing one entry and two slots. `max_locals` is the slot
    /// count, which is therefore not `locals.len()`.
    #[must_use]
    pub fn new(locals: Vec<VType>, max_locals: u16) -> Self {
        Self {
            bytes: Vec::new(),
            origins: Vec::new(),
            labels: Vec::new(),
            fixups: Vec::new(),
            frame_offsets: Vec::new(),
            handlers: Vec::new(),
            handler_frames: Vec::new(),
            locals,
            max_locals,
            stack: 0,
            max_stack: 0,
            error: None,
        }
    }

    /// How many words the operand stack currently holds.
    ///
    /// Exposed so a caller that keeps its own model of what is on the stack can
    /// check it against this one rather than trust it. A backend that leaves
    /// values on the stack between operations has two accounts of the same
    /// thing, and the emitted code is wrong long before anything here notices.
    #[must_use]
    pub fn depth(&self) -> i32 {
        self.stack
    }

    #[must_use]
    pub fn offset(&self) -> u16 {
        u16::try_from(self.bytes.len()).unwrap_or(u16::MAX)
    }

    fn fail(&mut self, error: Error) {
        if self.error.is_none() {
            self.error = Some(error);
        }
    }

    pub fn label(&mut self) -> Label {
        self.labels.push(None);
        Label(u32::try_from(self.labels.len() - 1).unwrap_or(u32::MAX))
    }

    /// Place a label here, and record that a frame is needed at this offset.
    ///
    /// Refuses a non-empty operand stack: see [`Error::StackNotEmptyAtLabel`].
    pub fn bind(&mut self, label: Label) {
        let at = self.offset();
        if self.stack != 0 {
            self.fail(Error::StackNotEmptyAtLabel {
                at,
                depth: self.stack,
            });
        }
        if let Some(slot) = self.labels.get_mut(label.0 as usize) {
            *slot = Some(at);
        }
        if !self.frame_offsets.contains(&at) {
            self.frame_offsets.push(at);
        }
    }

    /// Guard everything between two labels with a handler.
    ///
    /// Declaration order **is** search order (JVMS 4.7.3), so these are kept in
    /// the order they were declared rather than sorted by offset.
    pub fn try_catch(&mut self, start: Label, end: Label, target: Label, catch_type: &str) {
        self.handlers.push(PendingHandler {
            start,
            end,
            target,
            catch_type: catch_type.to_owned(),
        });
    }

    /// Place a handler's entry here.
    ///
    /// This is [`bind`](Self::bind)'s one exception, and the only place in this
    /// emitter where a block begins with something on the operand stack: the
    /// JVM pushes the caught throwable before transferring control, so the
    /// depth here is one by the platform's doing rather than by anything the
    /// code did. `bind` refuses that, and refusing it everywhere else is still
    /// the right rule -- which is why this is a second method and not a flag on
    /// the first.
    ///
    /// Nothing may fall through into a handler. The caller ends the guarded
    /// range with a jump or a return, and the verifier says so if it does not.
    pub fn bind_handler(&mut self, label: Label, catch_type: &str) {
        let at = self.offset();
        if let Some(slot) = self.labels.get_mut(label.0 as usize) {
            *slot = Some(at);
        }
        self.stack = 1;
        self.max_stack = self.max_stack.max(1);
        let thrown = VType::Object(catch_type.to_owned());
        match self
            .handler_frames
            .iter_mut()
            .find(|(offset, _)| *offset == at)
        {
            Some(existing) => existing.1 = thrown,
            None => self.handler_frames.push((at, thrown)),
        }
    }

    /// The one place bytes are appended, so the origin cannot be forgotten and
    /// the stack depth cannot go untracked.
    fn emit(&mut self, origin: &Origin, bytes: &[u8], pops: u16, pushes: u16) {
        let at = self.offset();
        self.origins.push((at, origin.clone()));
        self.bytes.extend_from_slice(bytes);
        self.stack -= i32::from(pops);
        if self.stack < 0 {
            self.fail(Error::StackUnderflow { at });
        }
        self.stack += i32::from(pushes);
        self.max_stack = self.max_stack.max(self.stack);
    }

    fn op(&mut self, origin: &Origin, opcode: u8, pops: u16, pushes: u16) {
        self.emit(origin, &[opcode], pops, pushes);
    }

    fn op_u2(&mut self, origin: &Origin, opcode: u8, operand: u16, pops: u16, pushes: u16) {
        let [hi, lo] = operand.to_be_bytes();
        self.emit(origin, &[opcode, hi, lo], pops, pushes);
    }

    // ----- locals -------------------------------------------------------

    /// A slot index, using the one-byte forms where they exist and the `wide`
    /// prefix past 255. Which form is used is decided here rather than by a
    /// caller, so a method with 300 locals is not a different code path.
    fn slot_op(&mut self, origin: &Origin, kind: Kind, slot: u16, storing: bool) {
        let (base, short) = if storing {
            (insn::STORE, insn::STORE_0)
        } else {
            (insn::LOAD, insn::LOAD_0)
        };
        let (pops, pushes) = if storing {
            (kind.words(), 0)
        } else {
            (0, kind.words())
        };
        let family = kind as u8;
        if slot < 4 {
            let opcode = short + family * 4 + u8::try_from(slot).unwrap_or(0);
            self.op(origin, opcode, pops, pushes);
        } else if let Ok(narrow) = u8::try_from(slot) {
            self.emit(origin, &[base + family, narrow], pops, pushes);
        } else {
            let [hi, lo] = slot.to_be_bytes();
            self.emit(origin, &[insn::WIDE, base + family, hi, lo], pops, pushes);
        }
    }

    pub fn load(&mut self, origin: &Origin, kind: Kind, slot: u16) {
        self.slot_op(origin, kind, slot, false);
    }

    pub fn store(&mut self, origin: &Origin, kind: Kind, slot: u16) {
        self.slot_op(origin, kind, slot, true);
    }

    /// Store a default into every slot the parameters did not fill.
    ///
    /// This is what makes the stack map design in [`crate::frames`] true rather
    /// than merely intended: the frame declares a type for every slot, and the
    /// verifier will not accept a frame naming a slot nothing has assigned. The
    /// stores cost a handful of bytes and are dead by the time C2 sees them --
    /// which is a claim to measure rather than to trust, and `benchmarks/cases/fib`
    /// is where.
    ///
    /// `from_slot` is one past the last parameter: parameters arrive assigned
    /// and re-initializing one would erase the argument.
    pub fn initialize_locals(&mut self, origin: &Origin, from_slot: u16) {
        let mut slot = 0u16;
        let locals = std::mem::take(&mut self.locals);
        for local in &locals {
            if slot >= from_slot {
                match local {
                    VType::Integer => {
                        self.op(origin, insn::ICONST_0, 0, 1);
                        self.store(origin, Kind::Int, slot);
                    }
                    VType::Float => {
                        self.op(origin, insn::FCONST_0, 0, 1);
                        self.store(origin, Kind::Float, slot);
                    }
                    VType::Long => {
                        self.op(origin, insn::LCONST_0, 0, 2);
                        self.store(origin, Kind::Long, slot);
                    }
                    VType::Double => {
                        self.op(origin, insn::DCONST_0, 0, 2);
                        self.store(origin, Kind::Double, slot);
                    }
                    VType::Object(_) | VType::Null => {
                        self.const_null(origin);
                        self.store(origin, Kind::Ref, slot);
                    }
                    // Nothing can be stored into a `Top` slot, and nothing may
                    // read one either -- it is the declaration that a slot is
                    // unused rather than untyped.
                    VType::Top => {}
                }
            }
            slot += local.slots();
        }
        self.locals = locals;
    }

    // ----- constants ----------------------------------------------------

    fn ldc(&mut self, origin: &Origin, index: u16, pushes: u16) {
        if pushes == 2 {
            self.op_u2(origin, insn::LDC2_W, index, 0, 2);
        } else if let Ok(narrow) = u8::try_from(index) {
            self.emit(origin, &[insn::LDC, narrow], 0, 1);
        } else {
            self.op_u2(origin, insn::LDC_W, index, 0, 1);
        }
    }

    pub fn const_int(&mut self, origin: &Origin, pool: &mut Pool, value: i32) {
        match value {
            -1..=5 => {
                let opcode =
                    u8::try_from(i32::from(insn::ICONST_0) + value).unwrap_or(insn::ICONST_0);
                self.op(origin, opcode, 0, 1);
            }
            -128..=127 => {
                let byte = i8::try_from(value).unwrap_or(0).cast_unsigned();
                self.emit(origin, &[insn::BIPUSH, byte], 0, 1);
            }
            -32768..=32767 => {
                let short = i16::try_from(value).unwrap_or(0).cast_unsigned();
                self.op_u2(origin, insn::SIPUSH, short, 0, 1);
            }
            _ => {
                let index = pool.integer(value);
                self.ldc(origin, index, 1);
            }
        }
    }

    pub fn const_long(&mut self, origin: &Origin, pool: &mut Pool, value: i64) {
        if value == 0 || value == 1 {
            let opcode = insn::LCONST_0 + u8::try_from(value).unwrap_or(0);
            self.op(origin, opcode, 0, 2);
        } else {
            let index = pool.long(value);
            self.ldc(origin, index, 2);
        }
    }

    /// A `double` constant.
    ///
    /// The short forms are compared **by bits**, not by value: `dconst_0`
    /// pushes `+0.0`, and `-0.0 == 0.0` is true in Rust as it is in JavaScript.
    /// A value comparison would therefore emit `+0.0` where the program wrote
    /// `-0.0`, which `Object.is` and `1/x` both observe -- and which this
    /// repository has a whole `zero_sign` analysis about.
    pub fn const_double(&mut self, origin: &Origin, pool: &mut Pool, value: f64) {
        if value.to_bits() == 0.0f64.to_bits() {
            self.op(origin, insn::DCONST_0, 0, 2);
        } else if value.to_bits() == 1.0f64.to_bits() {
            self.op(origin, insn::DCONST_0 + 1, 0, 2);
        } else {
            let index = pool.double(value);
            self.ldc(origin, index, 2);
        }
    }

    pub fn const_float(&mut self, origin: &Origin, pool: &mut Pool, value: f32) {
        let bits = value.to_bits();
        if bits == 0.0f32.to_bits() {
            self.op(origin, insn::FCONST_0, 0, 1);
        } else if bits == 1.0f32.to_bits() {
            self.op(origin, insn::FCONST_0 + 1, 0, 1);
        } else if bits == 2.0f32.to_bits() {
            self.op(origin, insn::FCONST_0 + 2, 0, 1);
        } else {
            let index = pool.float(value);
            self.ldc(origin, index, 1);
        }
    }

    pub fn const_string(&mut self, origin: &Origin, pool: &mut Pool, text: &str) {
        let index = pool.string(text);
        self.ldc(origin, index, 1);
    }

    pub fn const_text(
        &mut self,
        origin: &Origin,
        pool: &mut Pool,
        text: &nts_semantic_schema::JsText,
    ) {
        let index = pool.string_text(text);
        self.ldc(origin, index, 1);
    }

    pub fn const_null(&mut self, origin: &Origin) {
        self.op(origin, insn::ACONST_NULL, 0, 1);
    }

    // ----- arithmetic ---------------------------------------------------

    /// One of the four-wide arithmetic families: `insn::ADD`, `SUB`, `MUL`,
    /// `DIV`, `REM`.
    /// The arithmetic families are indexed by [`Kind`], and `Kind::Ref` is one
    /// past the end of every one of them.
    ///
    /// `IADD` through `DADD` are consecutive and `Kind::Ref` is 4, so
    /// `ADD + Ref` is the opcode *after* `DADD` -- a real instruction, from an
    /// unrelated family, emitted silently. `NEG + Ref` is `ishl`, which is how
    /// a negated bigint arrived at the verifier as "type `NtsBigInt` is not
    /// assignable to integer" a hundred bytes from where it was produced.
    ///
    /// So the families refuse a reference rather than indexing past themselves.
    /// There is no arithmetic instruction for a reference on this machine, and
    /// an emitter asking for one has made a mistake that should not become
    /// bytes.
    fn arithmetic_kind(&mut self, kind: Kind) -> Option<u8> {
        if kind == Kind::Ref {
            self.fail(Error::BadDescriptor(
                "an arithmetic instruction on a reference, which the JVM has none of".to_owned(),
            ));
            return None;
        }
        Some(kind as u8)
    }

    /// Whether a kind is one the two-row integral families can index.
    ///
    /// See [`Self::bitwise`]. Separate from `arithmetic_kind` because the
    /// four-row families accept a float and these do not, and the failure is a
    /// neighbouring opcode in both cases.
    fn integral(&mut self, kind: Kind) -> bool {
        if matches!(kind, Kind::Int | Kind::Long) {
            return true;
        }
        self.fail(Error::BadDescriptor(format!(
            "a bitwise or shift instruction on a {kind:?}, which the JVM has \
             only integral forms of"
        )));
        false
    }

    pub fn arithmetic(&mut self, origin: &Origin, family: u8, kind: Kind) {
        let Some(index) = self.arithmetic_kind(kind) else {
            return;
        };
        let words = kind.words();
        self.op(origin, family + index, words * 2, words);
    }

    pub fn negate(&mut self, origin: &Origin, kind: Kind) {
        let Some(index) = self.arithmetic_kind(kind) else {
            return;
        };
        let words = kind.words();
        self.op(origin, insn::NEG + index, words, words);
    }

    /// One of the integral families: `insn::AND`, `OR`, `XOR`.
    ///
    /// **Integral**, and the family has two rows rather than four. `IOR + 0` is
    /// `ior` and `IOR + 1` is `lor`, so a `Double` -- which is not `Long` --
    /// silently selects `ior` and the two doubles on the stack are the wrong
    /// type for it. That is a *type* error the depth accounting cannot see:
    /// `ior` popping four words and pushing two is arithmetically consistent
    /// with a double result, so `Code::depth` stays balanced while the class
    /// becomes unloadable.
    ///
    /// It happened: `n === 0 ? 0 / 0 : n | 0` reaches here with `Float`
    /// operands. So the family refuses anything that is not an integer.
    pub fn bitwise(&mut self, origin: &Origin, family: u8, kind: Kind) {
        if !self.integral(kind) {
            return;
        }
        let words = kind.words();
        self.op(
            origin,
            family + u8::from(kind == Kind::Long),
            words * 2,
            words,
        );
    }

    /// `insn::SHL`, `SHR` or `USHR`. The shift *count* is always an `int` even
    /// when the value is a `long`, which is why this cannot use `bitwise`.
    pub fn shift(&mut self, origin: &Origin, family: u8, kind: Kind) {
        if !self.integral(kind) {
            return;
        }
        let words = kind.words();
        self.op(
            origin,
            family + u8::from(kind == Kind::Long),
            words + 1,
            words,
        );
    }

    pub fn convert(&mut self, origin: &Origin, opcode: u8, from: Kind, to: Kind) {
        self.op(origin, opcode, from.words(), to.words());
    }

    /// `lcmp`, `fcmpl`, `fcmpg`, `dcmpl`, `dcmpg`: pop two, push an `int` of
    /// -1, 0 or 1.
    ///
    /// Prefer [`Code::branch_float`] for a floating comparison: the `l`/`g`
    /// suffix and the branch that reads it have exactly one correct pairing,
    /// and this entry point cannot enforce it.
    pub fn compare(&mut self, origin: &Origin, opcode: u8, kind: Kind) {
        self.op(origin, opcode, kind.words() * 2, 1);
    }

    /// A floating-point comparison and the branch that reads it, chosen
    /// together because they are one decision.
    ///
    /// # The pairing, and why it is not a caller's business
    ///
    /// `dcmpg` answers `1` when either operand is `NaN` and `dcmpl` answers
    /// `-1`. JavaScript requires every relational operator to be **false**
    /// against `NaN`, so each comparison needs the form whose `NaN` answer the
    /// following branch rejects:
    ///
    /// ```text
    /// a <  b   dcmpg + iflt      1 is not < 0
    /// a <= b   dcmpg + ifle      1 is not <= 0
    /// a >  b   dcmpl + ifgt     -1 is not > 0
    /// a >= b   dcmpl + ifge     -1 is not >= 0
    /// a == b   dcmpl + ifeq     -1 is not == 0
    /// a != b   dcmpl + ifne     -1 is != 0, which is right: NaN != x is true
    /// ```
    ///
    /// Splitting this across two calls is how it gets written backwards, and
    /// backwards is silent on every input except `NaN` -- so the two are one
    /// call. The first version of this crate had them apart and had the rule
    /// inverted; the hostile pool in the differential carries a `NaN` and would
    /// have found it later and further from the cause.
    pub fn branch_float(&mut self, origin: &Origin, compare: Compare, kind: Kind, target: Label) {
        self.branch_float_when(origin, compare, false, kind, target);
    }

    /// The same, taking the branch when the comparison is **false**.
    ///
    /// # Why this is not `branch_float(compare.inverted(), ..)`
    ///
    /// Because `!(a > b)` is not `a <= b`. Against `NaN` both are false, so the
    /// negation of the first is *true* and the second is not -- the relational
    /// operators are not a total order and inverting one does not give its
    /// complement.
    ///
    /// Concretely: `a > b` is `dcmpl` then `ifgt`, and `NaN` makes `dcmpl`
    /// answer -1, which `ifgt` rejects. Its negation must therefore be `dcmpl`
    /// then `ifle`, which -1 *accepts*. Inverting the comparison instead would
    /// pick `dcmpg` -- a different `NaN` answer -- and quietly reject it twice.
    ///
    /// So the comparison chooses the `dcmp` form and the negation chooses only
    /// the branch. This is the same bug as pairing `dcmpl` with `iflt`, made
    /// available again by the inverter that fixed it: `examples/conditionals`
    /// answered `sign(NaN)` as 1 where node answers 0, and the differential
    /// found it on its first run.
    pub fn branch_float_when(
        &mut self,
        origin: &Origin,
        compare: Compare,
        negate: bool,
        kind: Kind,
        target: Label,
    ) {
        // Chosen from the comparison as written, *not* from the test below.
        let opcode = match (kind, compare) {
            (Kind::Float, Compare::Lt | Compare::Le) => insn::FCMPG,
            (Kind::Float, _) => insn::FCMPL,
            (_, Compare::Lt | Compare::Le) => insn::DCMPG,
            (_, _) => insn::DCMPL,
        };
        self.compare(origin, opcode, kind);
        let test = if negate { compare.inverted() } else { compare };
        self.branch_zero(origin, test, target);
    }

    // ----- control flow -------------------------------------------------

    fn branch(&mut self, origin: &Origin, opcode: u8, target: Label, pops: u16) {
        let from = self.offset();
        let operand = from.saturating_add(1);
        self.emit(origin, &[opcode, 0, 0], pops, 0);
        self.fixups.push(Fixup {
            from,
            operand,
            label: target,
            wide: false,
        });
    }

    /// `ifeq`..`ifle`: compare one `int` against zero.
    pub fn branch_zero(&mut self, origin: &Origin, compare: Compare, target: Label) {
        self.branch(origin, insn::IFEQ + compare as u8, target, 1);
    }

    /// `if_icmpeq`..`if_icmple`: compare two `int`s.
    pub fn branch_int(&mut self, origin: &Origin, compare: Compare, target: Label) {
        self.branch(origin, insn::IF_ICMPEQ + compare as u8, target, 2);
    }

    /// `if_acmpeq` / `if_acmpne`: reference identity, which is what JavaScript
    /// `===` means on an object and is **not** what it means on a string.
    pub fn branch_ref(&mut self, origin: &Origin, equal: bool, target: Label) {
        self.branch(origin, insn::IF_ACMPEQ + u8::from(!equal), target, 2);
    }

    /// `ifnull` / `ifnonnull`: is one reference there.
    ///
    /// Separate from [`Code::branch_ref`], which compares *two* references and
    /// pops two. Nothing reached for these until a managed value had to become
    /// a boolean, which is why they were in `insn` and not here.
    pub fn branch_present(&mut self, origin: &Origin, present: bool, target: Label) {
        self.branch(
            origin,
            if present {
                insn::IFNONNULL
            } else {
                insn::IFNULL
            },
            target,
            1,
        );
    }

    pub fn goto(&mut self, origin: &Origin, target: Label) {
        self.branch(origin, insn::GOTO, target, 0);
    }

    /// Pop an integer and dispatch by keys supplied in ascending order.
    pub fn lookup_switch(&mut self, origin: &Origin, default: Label, cases: &[(i32, Label)]) {
        let from = self.offset();
        let padding = (3 - from % 4) as usize;
        self.emit(origin, &[0xab, 0, 0, 0][..=padding], 1, 0);
        self.switch_target(origin, from, default);
        let count = u32::try_from(cases.len()).expect("switch case count");
        self.emit(origin, &count.to_be_bytes(), 0, 0);
        for &(key, target) in cases {
            self.emit(origin, &key.to_be_bytes(), 0, 0);
            self.switch_target(origin, from, target);
        }
    }

    /// Pop an integer and dispatch by a dense range of keys starting at zero.
    pub fn table_switch(&mut self, origin: &Origin, default: Label, cases: &[Label]) {
        let from = self.offset();
        let padding = (3 - from % 4) as usize;
        self.emit(origin, &[0xaa, 0, 0, 0][..=padding], 1, 0);
        self.switch_target(origin, from, default);
        self.emit(origin, &[0; 4], 0, 0);
        let high = i32::try_from(cases.len()).expect("switch case count") - 1;
        self.emit(origin, &high.to_be_bytes(), 0, 0);
        for &target in cases {
            self.switch_target(origin, from, target);
        }
    }

    fn switch_target(&mut self, origin: &Origin, from: u16, label: Label) {
        let operand = self.offset();
        self.emit(origin, &[0; 4], 0, 0);
        self.fixups.push(Fixup {
            from,
            operand,
            label,
            wide: true,
        });
    }

    /// `ireturn`..`areturn`, or `return` for `None`.
    pub fn ret(&mut self, origin: &Origin, kind: Option<Kind>) {
        if let Some(kind) = kind {
            self.op(origin, insn::RETURN_TYPED + kind as u8, kind.words(), 0);
        } else {
            self.op(origin, insn::RETURN_VOID, 0, 0);
        }
    }

    pub fn athrow(&mut self, origin: &Origin) {
        self.op(origin, insn::ATHROW, 1, 0);
    }

    // ----- fields and calls ---------------------------------------------

    pub fn get_static(
        &mut self,
        origin: &Origin,
        pool: &mut Pool,
        class: &str,
        name: &str,
        ty: &str,
    ) {
        let index = pool.field_ref(class, name, ty);
        self.op_u2(origin, insn::GETSTATIC, index, 0, descriptor::words(ty));
    }

    pub fn put_static(
        &mut self,
        origin: &Origin,
        pool: &mut Pool,
        class: &str,
        name: &str,
        ty: &str,
    ) {
        let index = pool.field_ref(class, name, ty);
        self.op_u2(origin, insn::PUTSTATIC, index, descriptor::words(ty), 0);
    }

    pub fn get_field(
        &mut self,
        origin: &Origin,
        pool: &mut Pool,
        class: &str,
        name: &str,
        ty: &str,
    ) {
        let index = pool.field_ref(class, name, ty);
        self.op_u2(origin, insn::GETFIELD, index, 1, descriptor::words(ty));
    }

    pub fn put_field(
        &mut self,
        origin: &Origin,
        pool: &mut Pool,
        class: &str,
        name: &str,
        ty: &str,
    ) {
        let index = pool.field_ref(class, name, ty);
        self.op_u2(origin, insn::PUTFIELD, index, 1 + descriptor::words(ty), 0);
    }

    fn invoke(
        &mut self,
        origin: &Origin,
        pool: &mut Pool,
        opcode: u8,
        class: &str,
        name: &str,
        signature: &str,
    ) {
        // Every invoke but `invokestatic` pops a receiver under the arguments.
        let receiver = u16::from(opcode != insn::INVOKESTATIC);
        let Some((arguments, result)) = descriptor::call_effect(signature) else {
            self.fail(Error::BadDescriptor(signature.to_owned()));
            return;
        };
        // `invokeinterface` is not routed through here, because it is neither
        // three bytes nor a `Methodref`. It has its own method below; this one
        // stays the three-byte shape it was.
        let index = pool.method_ref(class, name, signature);
        self.op_u2(origin, opcode, index, arguments + receiver, result);
    }

    /// `invokeinterface`, which is five bytes where every other invoke is three.
    ///
    /// The two extra bytes are a count and a zero. The count is the argument
    /// words *including* the receiver -- the same number this method already
    /// computes to know what to pop, which is why it is derived here rather
    /// than passed in: a caller that had to supply it would one day supply the
    /// word count of a `long` as one. The zero is reserved and JVMS 4.9.1
    /// requires it to be zero, so it is written rather than left to a caller.
    ///
    /// The pool entry is an `InterfaceMethodref`, not a `Methodref`. Nothing
    /// checks that at verification: a mismatched tag resolves at the call and
    /// raises `IncompatibleClassChangeError` there, on the first execution of
    /// that site and not before. So the tag is chosen by which method emits the
    /// instruction, where it cannot be got wrong, rather than by an argument.
    pub fn invoke_interface(
        &mut self,
        origin: &Origin,
        pool: &mut Pool,
        class: &str,
        name: &str,
        signature: &str,
    ) {
        let Some((arguments, result)) = descriptor::call_effect(signature) else {
            self.fail(Error::BadDescriptor(signature.to_owned()));
            return;
        };
        let popped = arguments + 1;
        let index = pool.interface_method_ref(class, name, signature);
        let [hi, lo] = index.to_be_bytes();
        // The count is a `u1`. A method whose arguments exceed 255 words cannot
        // be called through an interface at all, and the class file has no way
        // to say so -- `Class::to_bytes` refuses a method with more than 255
        // argument words before reaching here, which is the same limit.
        let count = u8::try_from(popped).unwrap_or(u8::MAX);
        self.emit(
            origin,
            &[insn::INVOKEINTERFACE, hi, lo, count, 0],
            popped,
            result,
        );
    }

    pub fn invoke_static(
        &mut self,
        origin: &Origin,
        pool: &mut Pool,
        class: &str,
        name: &str,
        signature: &str,
    ) {
        self.invoke(origin, pool, insn::INVOKESTATIC, class, name, signature);
    }

    pub fn invoke_virtual(
        &mut self,
        origin: &Origin,
        pool: &mut Pool,
        class: &str,
        name: &str,
        signature: &str,
    ) {
        self.invoke(origin, pool, insn::INVOKEVIRTUAL, class, name, signature);
    }

    pub fn invoke_special(
        &mut self,
        origin: &Origin,
        pool: &mut Pool,
        class: &str,
        name: &str,
        signature: &str,
    ) {
        self.invoke(origin, pool, insn::INVOKESPECIAL, class, name, signature);
    }

    // ----- objects and arrays -------------------------------------------

    pub fn new_object(&mut self, origin: &Origin, pool: &mut Pool, class: &str) {
        let index = pool.class(class);
        self.op_u2(origin, insn::NEW, index, 0, 1);
    }

    /// `newarray` for a primitive element, `anewarray` for a reference one.
    pub fn new_array(&mut self, origin: &Origin, pool: &mut Pool, element: &str) {
        match insn::Kind::of(element) {
            Some(Kind::Ref) => {
                let index = pool.class(&descriptor::class_operand(element));
                self.op_u2(origin, insn::ANEWARRAY, index, 1, 1);
            }
            Some(_) => {
                self.emit(origin, &[insn::NEWARRAY, insn::array_type(element)], 1, 1);
            }
            None => self.fail(Error::BadDescriptor(element.to_owned())),
        }
    }

    pub fn array_length(&mut self, origin: &Origin) {
        self.op(origin, insn::ARRAYLENGTH, 1, 1);
    }

    /// `iaload`..`aaload`, plus the three narrow forms a `byte`, `char` or
    /// `short` array needs.
    pub fn array_load(&mut self, origin: &Origin, element: &str) {
        let opcode = match element.as_bytes().first() {
            Some(b'B' | b'Z') => insn::BALOAD,
            Some(b'C') => insn::CALOAD,
            Some(b'S') => insn::SALOAD,
            _ => {
                let Some(kind) = Kind::of(element) else {
                    self.fail(Error::BadDescriptor(element.to_owned()));
                    return;
                };
                insn::ARRAY_LOAD + kind as u8
            }
        };
        let pushes = descriptor::words(element);
        self.op(origin, opcode, 2, pushes);
    }

    pub fn array_store(&mut self, origin: &Origin, element: &str) {
        let opcode = match element.as_bytes().first() {
            Some(b'B' | b'Z') => insn::BASTORE,
            Some(b'C') => insn::CASTORE,
            Some(b'S') => insn::SASTORE,
            _ => {
                let Some(kind) = Kind::of(element) else {
                    self.fail(Error::BadDescriptor(element.to_owned()));
                    return;
                };
                insn::ARRAY_STORE + kind as u8
            }
        };
        self.op(origin, opcode, 2 + descriptor::words(element), 0);
    }

    pub fn check_cast(&mut self, origin: &Origin, pool: &mut Pool, ty: &str) {
        let index = pool.class(&descriptor::class_operand(ty));
        self.op_u2(origin, insn::CHECKCAST, index, 1, 1);
    }

    pub fn instance_of(&mut self, origin: &Origin, pool: &mut Pool, ty: &str) {
        let index = pool.class(&descriptor::class_operand(ty));
        self.op_u2(origin, insn::INSTANCEOF, index, 1, 1);
    }

    pub fn dup(&mut self, origin: &Origin) {
        self.op(origin, insn::DUP, 0, 1);
    }

    /// Duplicate the long or double on top of the operand stack.
    pub fn dup_wide(&mut self, origin: &Origin) {
        self.op(origin, insn::DUP2, 2, 4);
    }

    pub fn pop(&mut self, origin: &Origin, words: u16) {
        let opcode = if words == 2 { insn::POP2 } else { insn::POP };
        self.op(origin, opcode, words, 0);
    }

    // ----- finishing ----------------------------------------------------

    /// Resolve every branch and hand back the body, or the first thing that
    /// went wrong.
    pub fn finish(mut self, pool: &Pool) -> Result<Body, Error> {
        if pool.overflowed() {
            self.fail(Error::PoolOverflow);
        }
        // 65,534 rather than 65,535: `code_length` is a `u4` in the file, but
        // JVMS 4.9.1 caps a method at 65,535 bytes and an offset must be able
        // to name one past the end.
        if self.bytes.len() > 65_534 {
            self.fail(Error::CodeTooLong(self.bytes.len()));
        }
        self.resolve_branches();
        if let Some(error) = self.error {
            return Err(error);
        }
        self.finish_body()
    }

    fn resolve_branches(&mut self) {
        for fixup in &self.fixups {
            let Some(Some(to)) = self.labels.get(fixup.label.0 as usize).copied() else {
                if self.error.is_none() {
                    self.error = Some(Error::UnboundLabel);
                }
                continue;
            };
            let distance = i64::from(to) - i64::from(fixup.from);
            let width = if fixup.wide { 4 } else { 2 };
            if !fixup.wide && i16::try_from(distance).is_err() {
                if self.error.is_none() {
                    self.error = Some(Error::BranchOutOfRange {
                        at: fixup.from,
                        distance,
                    });
                }
                continue;
            }
            let start = usize::from(fixup.operand);
            if let Some(operand) = self.bytes.get_mut(start..start + width) {
                operand.copy_from_slice(&distance.to_be_bytes()[8 - width..]);
            }
        }
    }

    fn finish_body(mut self) -> Result<Body, Error> {
        // The method's entry frame is implicit, and a branch back to it is not:
        // a loop at the first instruction names its frame like any other. Only
        // a method whose slots are all parameters has one there, since a
        // prologue would stand before it.
        let returns_to_the_start = self
            .fixups
            .iter()
            .any(|fixup| self.labels.get(fixup.label.0 as usize) == Some(&Some(0)));
        self.frame_offsets
            .retain(|at| *at != 0 || returns_to_the_start);
        self.frame_offsets.sort_unstable();
        self.frame_offsets.dedup();
        // Resolved here rather than as they are declared, because a handler
        // commonly guards a range whose end is not yet placed.
        let mut handlers = Vec::with_capacity(self.handlers.len());
        for pending in &self.handlers {
            let placed = |label: Label| self.labels.get(label.0 as usize).copied().flatten();
            let (Some(start), Some(end), Some(target)) = (
                placed(pending.start),
                placed(pending.end),
                placed(pending.target),
            ) else {
                return Err(Error::UnboundLabel);
            };
            handlers.push(Handler {
                start,
                end,
                target,
                catch_type: pending.catch_type.clone(),
            });
        }
        Ok(Body {
            max_stack: u16::try_from(self.max_stack).unwrap_or(u16::MAX),
            max_locals: self.max_locals,
            code: self.bytes,
            origins: self.origins,
            frame_offsets: self.frame_offsets,
            locals: self.locals,
            handlers,
            handler_frames: self.handler_frames,
        })
    }
}
