//! Choose an iterator or indexed walk and lower for-in/for-of binding, stepping, and reads across supported representations.

use super::answered_records::Answer;
use super::for_await::FromSync;
use super::iterator_calls::Entry;
use super::{
    Absent, BinOp, Callee, Diagnostic, Exit, FuncBuilder, HirType, ManagedType, MemberKey, NodeId,
    OpKind, Origin, PatternScope, PropertyKey, Step, SymbolId, TypeId, TypeKind, UnOp, ValueId,
    abstract_generator_kind, describe, syntax,
};
use nts_semantic_schema::VariableKind;

/// A table walk's cursor: `nts_map_next`'s `int32_t`, below `NTS_MAX_LENGTH`
/// (`runtime::SIGNATURES` and the header beside the helper). Started, tested
/// and stepped in its own type, so the walk converts nothing.
pub(super) const TABLE_CURSOR: HirType = HirType::Int {
    bits: 32,
    signed: true,
};

/// What a `for...of` head binds. See [`Lowering::for_of_head`].
pub(super) enum Head {
    /// Names taking the values the walk produces, in order.
    /// **`Option`, because an elision has no name.** `for (const [, v] of m)`
    /// binds one name and consumes two positions, and a hole is exactly the
    /// difference: nothing to bind, and the next element one further along. A
    /// `Vec<NodeId>` could not say that, and the two facts have to travel
    /// together or the count and the binding disagree.
    InOrder(Vec<Option<NodeId>>),
    /// The two halves of a pair walk's pair, where brackets take it apart and
    /// one of them is a pattern: `[name, [left, right]]`. Each is a name, a
    /// pattern or a hole, and no pair is built to be read once.
    Halves([Option<NodeId>; 2]),
    /// A pattern applied to the one value the walk produces.
    Pattern(NodeId),
    /// A **target that already exists**, assigned once per iteration.
    ///
    /// `for (v of xs)` and `for (o.k of xs)` declare nothing: the language
    /// permits any assignment target in the head, and the loop writes to it
    /// exactly as an assignment statement would. So this carries the target
    /// *expression* rather than a name -- `place_of` is what turns it into
    /// somewhere to write, and it already knows every shape an assignment can
    /// have, including a getter-backed property and a readonly field.
    Assign(NodeId),
}

impl Head {
    /// The one node that takes the walk's one value.
    pub(super) fn bound(&self) -> Option<NodeId> {
        match self {
            Self::InOrder(names) => names.first().copied().flatten(),
            Self::Halves(_) => None,
            Self::Pattern(node) | Self::Assign(node) => Some(*node),
        }
    }
}

/// `for await` adds a keyword before the same head/source/body schedule.
pub(super) fn for_each_parts(probe: &FuncBuilder, id: NodeId) -> Option<(bool, [NodeId; 3])> {
    let mut awaiting = false;
    let children: Vec<_> = probe
        .children(id)
        .into_iter()
        .filter(|child| {
            if probe.kind_of(*child) == Some(syntax::AWAIT_KEYWORD) {
                awaiting = true;
                false
            } else {
                true
            }
        })
        .collect();
    Some((awaiting, children.try_into().ok()?))
}

/// How a `for...of` steps through what it was given.
///
/// Three shapes, and each is a cursor and three questions: where it starts,
/// whether it is still going, and what it reads. Naming them together is what
/// lets one loop serve an array, a table and a string -- the alternative was
/// three loops that would drift apart, since `break`, `continue` and the
/// loop-carried names are the same problem in all three.
///
/// The array case still emits exactly the counted loop it emitted before this
/// existed, which is the whole of what "typed code pays nothing" means here.
/// Which of a value's two sequences a `for` loop walks.
///
/// `for...of` walks the elements and `for...in` walks the keys, and for a
/// compiled object the second is the layout's field names. One loop serves both
/// because everything after the sequence is identical -- the cursor, the latch,
/// `break` and `continue`, and the loop-carried names.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Over {
    Elements,
    Keys,
}

/// What a counted walk hands the head, per step.
///
/// The index a counted loop already keeps *is* the key `xs.keys()` yields and
/// the first half of what `xs.entries()` yields, so all three are one walk
/// reading its own cursor rather than three walks over the same array. Nothing
/// is allocated and no pair is built, which is the same argument
/// [`Walk::Entries`] makes for a `Map`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Binds {
    /// `for (const v of xs)` and `of xs.values()`.
    Element,
    /// `for (const i of xs.keys())`. The walk's element *is* the index, so its
    /// element type is a number rather than the array's.
    Position,
    /// `for (const [i, v] of xs.entries())`, in that order.
    PositionAndElement,
}

/// A method a [`Walk::Native`] calls: its name, its declaration, and the
/// signature its instantiation gives it.
type NativeMethod = (String, NodeId, nts_semantic_schema::SignatureRecord);

/// What a [`Walk::Native`] walks by.
#[derive(Clone)]
pub(super) struct NativeWalk {
    pub(super) by: NativeBy,
    pub(super) element: HirType,
    /// The sequence, for what a call through a slot reports against.
    pub(super) site: NodeId,
    /// Whether each element is read as `element` where that is a kind of what
    /// the binding answers: a collection a binding implements, whose lib.dom
    /// type says what it holds ([`FuncBuilder::delegated_walk`]).
    pub(super) narrows: bool,
}

/// The two ways a Windows Runtime sequence is walked, as its
/// `[Symbol.iterator]`'s `@ntsIterate` names them.
#[derive(Clone)]
pub(super) enum NativeBy {
    /// A vector (`IVector<T>`, `IVectorView<T>`): `GetAt(i)` while
    /// `i < get_Size()`, with the vector as `this` -- as an array is walked.
    Vector(Box<VectorMethods>),
    /// Any other `IIterable<T>`: `First()` once, for the iterator walked;
    /// then its `get_Current` each turn, and `MoveNext` in the latch.
    ///
    /// The cursor is whether there is a current element: `get_HasCurrent`
    /// once to start, and then what `MoveNext` answers, which is the same
    /// question asked after moving. So a step is two calls, as `CsWinRT`'s
    /// adapter makes it (`MoveNext`, `Current`), and no iterator object of the
    /// program's is made -- where the iteration protocol would allocate a
    /// result per element.
    Iterator(Box<IteratorMethods>),
}

/// The two methods a [`NativeBy::Vector`] walks by. Boxed, as the
/// iterator's four are, so the choice between them is a pointer.
#[derive(Clone)]
pub(super) struct VectorMethods {
    pub(super) size: NativeMethod,
    pub(super) at: NativeMethod,
}

/// The four methods a [`NativeBy::Iterator`] walks by: the iterable's
/// `First`, and its iterator's `get_HasCurrent`, `get_Current`, `MoveNext`.
#[derive(Clone)]
pub(super) struct IteratorMethods {
    first: NativeMethod,
    has: NativeMethod,
    current: NativeMethod,
    advance: NativeMethod,
}

#[derive(Clone)]
pub(super) enum Walk {
    /// `xs[i]` while `i < xs.length`, stepping by one.
    Counted { element: HirType, binds: Binds },
    /// A Windows Runtime vector (`IVector<T>`, `IVectorView<T>`), walked as
    /// an array is: `GetAt(i)` while `i < get_Size()`, the size asked each
    /// turn as `length` is, each a call through the instantiation's own
    /// table with its HRESULT checked. No iterator object and no query --
    /// C#'s `foreach` over the same vector makes a call a step too. Boxed:
    /// two signatures would make every walk, and every loop step, that size.
    Native(Box<NativeWalk>),
    /// The live entries of a `Map` or a `Set`.
    ///
    /// The cursor is an entry index rather than a position, because the entries
    /// are not contiguous -- a deleted one leaves a hole -- so the runtime is
    /// asked for the next live index rather than told to add one.
    Table {
        /// `nts_map_key_at` or `nts_map_value_at`. A `Set` stores its elements
        /// as keys, so iterating one and iterating `keys()` are the same read.
        read: &'static str,
        element: HirType,
        absent: Absent,
    },
    /// The entries of a `Map`, bound through `[key, value]`.
    ///
    /// Two names and two reads. Nothing materializes the pair: it is what the
    /// *language* says the element is, and building one per iteration to take
    /// apart immediately would be an allocation for nothing. The table holds
    /// keys and values in separate arrays, so this reads one of each.
    Entries {
        key: HirType,
        value: HirType,
        value_absent: Absent,
        /// `nts_map_value_at` for a `Map`. A `Set` stores no values at all, and
        /// its `entries()` yields `[v, v]` -- node agrees it is the same value
        /// twice -- so the second read is the key again.
        value_read: &'static str,
    },
    /// A user type's own iterator, stepped through `[Symbol.iterator]()` and
    /// `next()`.
    ///
    /// The only walk with no cursor. The other four know where they are from an
    /// index the loop advances; this one's entire state lives inside the
    /// iterator object, and the *call* to `next()` is what moves it. So one
    /// call answers both questions -- whether to go round again, and with what
    /// -- which is why the result is computed in the header and the body reads
    /// the element back out of it rather than reading the sequence at all.
    ///
    /// That is also why the latch is the header: `continue` has to reach the
    /// `next()` call, and a step written anywhere else is a step `continue`
    /// skips. `Step::None` says exactly this.
    Protocol {
        /// The iterator, made once before the loop and never reassigned, so it
        /// is an ordinary dominating value rather than a carried one.
        iterator: ValueId,
        /// `next()` on it, resolved once instead of per iteration.
        next: Next,
        /// What `next()` hands back, and where the two fields sit in it.
        answer: Answer,
        element: HirType,
    },
    /// A generator, stepped by its own resumption.
    ///
    /// The protocol without the object. `[Symbol.iterator]()` on a user type
    /// builds an iterator and `next()` returns a `{ value, done }`; a generator
    /// *is* its iterator -- the frame [`super::suspend`](crate::hir::suspend) builds is the state,
    /// and the resumption both advances it and answers whether it is over. So
    /// there is nothing to allocate per step and no result object at all: the
    /// element is left in the frame and `done` comes back as the return value.
    ///
    /// Cursorless for the same reason [`Walk::Protocol`] is, and with the same
    /// consequence: the header is the latch, because the resumption is called
    /// there and `continue` has to reach it.
    Generator {
        /// The frame, made once by calling the generator before the loop.
        frame: ValueId,
        /// `f__resume(frame)`, which [`super::suspend`](crate::hir::suspend) has not built yet.
        resume: Callee,
        element: HirType,
        /// Whether this is an `async function*`, driven by `for await`.
        ///
        /// A flag on this walk rather than a variant beside it, because it *is*
        /// this walk: the cursorless shape, the header as the latch, the
        /// element read out of the frame and `done` deciding whether to go
        /// round again are all the same. Only the step differs -- one call
        /// against a promise made, a resumption run and a suspension awaited --
        /// and a second variant would have meant an arm in each of the ten
        /// matches that only ever said "the same as a generator".
        asynchronous: bool,
        /// Whether `resume` is a **raising** resumption, so the step has to test
        /// the flag it may set.
        ///
        /// A field rather than a test of `resume`'s spelling, for the reason
        /// [`FuncBuilder::tested_for_a_raise`] is one predicate: the site that
        /// *names* the resumption and the site that *tests* after it are
        /// different functions, and two derivations of "is this one raising"
        /// disagreeing is a `throw` nobody looks for. `outcomes/a-generator-
        /// that-throws-stepped-inside-a-try` is what that looked like -- the
        /// loop read `done`, exited normally, and the flag it left set was read
        /// by an unrelated call, so two arms of one program reported each
        /// other's outcome.
        raises: bool,
        /// How requests of it queue, where its class is stepped by hand
        /// somewhere: each step is then a request like any other, and
        /// `stepped` is the `IteratorResult` it answered -- whose `value` is
        /// the field a frame keeps its element in.
        queue: Option<std::rc::Rc<super::async_generators::Queue>>,
    },
    /// The code points of a string, which are one or two units wide.
    ///
    /// Not the code *units*: node yields three items for `"a\u{1F600}b"` where
    /// `length` is four, and stepping by one unit would hand the body the
    /// halves of a surrogate pair as two separate strings.
    Text,
}

impl Walk {
    /// How the walk reads what `next()` answers; `None` where it calls none.
    pub(super) const fn answer(&self) -> Option<&Answer> {
        match self {
            Self::Protocol { answer, .. } => Some(answer),
            _ => None,
        }
    }
}

/// What a step of [`Walk::Protocol`] calls.
#[derive(Clone)]
pub(super) enum Next {
    /// A method: its entry, whether that is the raising one, and the array type
    /// of a rest parameter, which is given an empty one.
    Method {
        callee: Callee,
        raises: bool,
        rest: Option<HirType>,
    },
    /// The function the iterator held as `next` when the walk began.
    Held(ValueId),
}

/// How `[Symbol.iterator]()` is called on a type of the program's own.
pub(super) struct Acquisition {
    pub(super) entry: Entry,
    /// What it answers: an iterator object, or the frame of a generator.
    pub(super) iterator: HirType,
    /// The generator whose frame that is.
    pub(super) reserved: Option<usize>,
}

/// How an iterator object is stepped: [`Walk::Protocol`] without the iterator.
pub(super) struct Stepping {
    next: Entry,
    rest: Option<HirType>,
    answer: Answer,
    element: HirType,
}

impl FuncBuilder<'_> {
    /// A node's children assigned to their declared property slots.
    ///
    /// [`Self::children`] returns only the children that are *present*, so
    /// nothing about a position identifies which property it is. The node's
    /// presence bitmask does, one bit per property in visitor order.
    ///
    /// Reading positionally instead is wrong in two different ways, both of
    /// which happened: `for (;; i++)` becomes an infinite loop with `i++` as its
    /// condition, and `c ? a : b` picks up the `:` token as its true branch —
    /// which at least fails loudly, being a token where an expression belongs.
    /// `for (const x of xs)` over an array.
    ///
    /// Desugared to an index loop, which is what it is: the source names the
    /// element and this names the index. There is no iterator protocol here --
    /// `Symbol.iterator` is a dynamic dispatch through a property, and an array
    /// is the one case where the answer is known and the loop is a counter.
    /// Whether the loop runs again, built rather than lowered: the source has
    /// no node for this test.
    ///
    /// A position runs while it is inside the length; an entry index runs until
    /// the table says there is no next live entry; the protocol runs until the
    /// step it already took said it was done.
    pub(super) fn walk_condition(
        &mut self,
        walk: &Walk,
        at: ValueId,
        sequence: ValueId,
        origin: &Origin,
    ) -> Result<ValueId, Diagnostic> {
        Ok(match walk {
            // `done` says when to *stop*, so the loop runs while it is false.
            Walk::Protocol { .. } | Walk::Generator { .. } => self.push(
                OpKind::Unary {
                    op: UnOp::Not,
                    operand: at,
                },
                HirType::Bool,
                origin.clone(),
            ),
            Walk::Native(native) => match &native.by {
                NativeBy::Vector(methods) => {
                    let count =
                        self.call_native_walk(native.site, &methods.size, sequence, Vec::new())?;
                    let count = self.coerce(count, &HirType::NUMBER, native.site)?;
                    self.push(
                        OpKind::Binary {
                            op: BinOp::Lt,
                            lhs: at,
                            rhs: count,
                        },
                        HirType::Bool,
                        origin.clone(),
                    )
                }
                // The cursor is whether there is a current element.
                NativeBy::Iterator(_) => {
                    let zero = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
                    self.push(
                        OpKind::Binary {
                            op: BinOp::Ne,
                            lhs: at,
                            rhs: zero,
                        },
                        HirType::Bool,
                        origin.clone(),
                    )
                }
            },
            Walk::Counted { .. } | Walk::Text => {
                let length = self.push(OpKind::Length(sequence), HirType::NUMBER, origin.clone());
                self.push(
                    OpKind::Binary {
                        op: BinOp::Lt,
                        lhs: at,
                        rhs: length,
                    },
                    HirType::Bool,
                    origin.clone(),
                )
            }
            Walk::Table { .. } | Walk::Entries { .. } => self.table_cursor_is_live(at, origin),
        })
    }

    /// The cursor a walk steps, and `None` for the one that has none.
    ///
    /// A double, like the counter a hand-written `for` produces, so that
    /// specialization decides its machine type by the same rule rather than by
    /// which loop it came from. For an array and for text it is a position and
    /// starts at zero; for a table it is an entry index, and the entries are
    /// not contiguous, so the first live one is asked for rather than assumed.
    ///
    /// The protocol has none at all: the iterator holds its own place and
    /// `next()` is what moves it.
    /// What a walk walks, and its cursor, if it has one: the sequence itself,
    /// except that an iterable is walked by the iterator its `First` makes,
    /// whose cursor starts at whether it has a current element.
    ///
    /// And what the walk keeps on loan until the loop ends, which the caller
    /// gives back after it (`Self::unlend_walked`): the iterable an iterator
    /// was made from. See `nts_com_unlend`.
    pub(super) fn walk_start(
        &mut self,
        walk: &Walk,
        sequence: ValueId,
        origin: &Origin,
    ) -> Result<(ValueId, Option<u32>, Option<ValueId>), Diagnostic> {
        if matches!(walk, Walk::Protocol { .. } | Walk::Generator { .. }) {
            return Ok((sequence, None, None));
        }
        let index = self.synthetic_symbol();
        if let Walk::Native(native) = walk
            && let NativeBy::Iterator(methods) = &native.by
        {
            let iterator =
                self.call_native_walk(native.site, &methods.first, sequence, Vec::new())?;
            let present = self.call_native_walk(native.site, &methods.has, iterator, Vec::new())?;
            let start = self.cursor_of_presence(present, native.site, origin)?;
            self.bindings.insert(index, start);
            return Ok((iterator, Some(index), Some(sequence)));
        }
        let start = match walk {
            Walk::Table { .. } | Walk::Entries { .. } => self.first_table_cursor(sequence, origin),
            _ => self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone()),
        };
        self.bindings.insert(index, start);
        Ok((sequence, Some(index), None))
    }

    pub(super) fn first_table_cursor(&mut self, sequence: ValueId, origin: &Origin) -> ValueId {
        let zero = self.push(OpKind::ConstInt(0), TABLE_CURSOR, origin.clone());
        self.call_runtime("nts_map_next", vec![sequence, zero], TABLE_CURSOR, origin)
    }

    pub(super) fn table_cursor_is_live(&mut self, cursor: ValueId, origin: &Origin) -> ValueId {
        let zero = self.push(OpKind::ConstInt(0), TABLE_CURSOR, origin.clone());
        self.push(
            OpKind::Binary {
                op: BinOp::Ge,
                lhs: cursor,
                rhs: zero,
            },
            HirType::Bool,
            origin.clone(),
        )
    }

    /// The end of what a walk kept on loan, once its loop is over.
    pub(super) fn unlend_walked(&mut self, lent: Option<ValueId>, origin: &Origin) {
        if let Some(iterable) = lent {
            self.runtime_call(
                "nts_com_unlend",
                vec![iterable],
                HirType::Void,
                origin.clone(),
            );
        }
    }

    /// An iterator's `HasCurrent` or `MoveNext`, as the number a cursor is:
    /// 1 while there is a current element, 0 once there is not.
    fn cursor_of_presence(
        &mut self,
        present: ValueId,
        site: NodeId,
        origin: &Origin,
    ) -> Result<ValueId, Diagnostic> {
        let present = self.coerce(present, &HirType::Bool, site)?;
        Ok(self.push(OpKind::Convert(present), HirType::NUMBER, origin.clone()))
    }

    /// `[Symbol.iterator]()` on a user type, and what stepping it looks like.
    ///
    /// The iterator is built *here* rather than in the loop, because the
    /// language builds it once: `for (const x of thing)` calls
    /// `[Symbol.iterator]` a single time however many elements come out.
    ///
    /// Everything else this returns is resolved once too -- the callee for
    /// `next`, and which fields of its result hold `done` and `value` -- so the
    /// loop emits a call and two loads an iteration and asks no questions.
    fn protocol_walk(
        &mut self,
        sequence: NodeId,
        value: ValueId,
        ty: TypeId,
    ) -> Result<Walk, Diagnostic> {
        let acquired = self.acquisition(sequence, ty)?;
        self.check_what_is_walked(sequence, (value, ty), &acquired)?;
        let iterator = self.acquire(sequence, value, &acquired)?;
        // **A generator `[Symbol.iterator]()` is walked as a generator**, not as
        // an iterator object. What came back is a frame, which is *resumed*; it
        // has no `next` method, and asking the hierarchy for one answered `a
        // method `next` with no declaration in the hierarchy` -- a true sentence
        // about a question that should not have been asked.
        //
        // `generator_walk` derives the resumption's name from the call that made
        // the frame, and the call it wants is the one `acquire` pushed. That
        // is why this is here and not before the push: a generator has to be
        // walked where it was made, and this is where it was made.
        // **`reserved` is what knows a frame was made.** The test used to be
        // `generator_element_of(&iterator_ty)`, which asks whether the *declared
        // return type* looks like a generator --- and for a receiver whose static
        // type is an **interface** the declared return is `Iterator<T>`, which
        // satisfies it while the value is an ordinary iterator object rather than
        // a frame.
        //
        //     class Two { *[Symbol.iterator](): Iterator<number> { … } }
        //     const s = new Two();             lowered  (iterator_ty is a frame)
        //     const s: Seq = new Two();        refused  (iterator_ty is TypeId(5))
        //
        // Same object, and only the annotation differs. `reserved` is `Some`
        // exactly when the member's declaration is one of this program's
        // generators, which is exactly when the call produced a frame.
        if acquired.reserved.is_some() {
            return self.generator_walk(sequence, iterator);
        }
        let next = self.next_held_by(sequence, iterator)?;
        self.iterator_walk(sequence, iterator, next)
    }

    /// How `[Symbol.iterator]()` is called on a `ty`, and what it answers.
    /// Emits nothing.
    pub(super) fn acquisition(
        &mut self,
        sequence: NodeId,
        ty: TypeId,
    ) -> Result<Acquisition, Diagnostic> {
        let Some(iterator_member) =
            self.well_known_property_key(ty, nts_semantic_schema::WellKnownSymbol::Iterator)
        else {
            return Err(self.unsupported(sequence, "a `for...of` over a type with no iterator"));
        };
        let iterator_key = MemberKey::method(iterator_member.clone());
        let entry = self.implicit_member(sequence, ty, &iterator_key)?;
        if let Entry::Method(callee, _) = &entry
            && self.is_unimplemented(ty, &iterator_key, callee)
        {
            return Err(self.unsupported(
                sequence,
                "a walk of an interface whose `[Symbol.iterator]()` nothing in this program implements",
            ));
        }
        // **A generator `[Symbol.iterator]()` hands back its frame**, and
        // `member_returns` reads the declared `Generator<T, …>`, which has no
        // representation because this compiler does not build that object. The
        // frame is what the call produces, and it is found the way the explicit
        // call finds it: through the member's declaration.
        //
        // Asked before `member_returns` rather than as a fallback after it,
        // because the declared type is not *missing* here -- it is present and
        // wrong, so a fallback would never run.
        let reserved = self
            .member_declaration(ty, &iterator_member)
            .and_then(|declaration| self.generators.get(&declaration).copied());
        let iterator_ty = reserved
            .map(|index| HirType::Managed(ManagedType::Object(crate::hir::generator_frame(index))))
            .or_else(|| {
                self.implicit_answer(ty, &iterator_key)
                    .and_then(|ty| self.represent_result(ty))
            });
        let Some(iterator_ty) = iterator_ty else {
            return Err(self.unsupported(
                sequence,
                "a `[Symbol.iterator]()` whose result has no representation",
            ));
        };
        Ok(Acquisition {
            entry,
            iterator: iterator_ty,
            reserved,
        })
    }

    /// `value[Symbol.iterator]()`, as [`Self::acquisition`] found it.
    pub(super) fn acquire(
        &mut self,
        sequence: NodeId,
        value: ValueId,
        acquired: &Acquisition,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(sequence);
        let (callee, raises) = match &acquired.entry {
            Entry::Method(callee, raises) => (callee.clone(), *raises),
            Entry::Held(held) => {
                let function =
                    self.held_function(sequence, value, held, "the value is not iterable")?;
                return self.call_held(sequence, value, function, &acquired.iterator);
            }
        };
        let iterator = self.push(
            OpKind::Call {
                callee,
                args: vec![value],
                frame: None,
            },
            acquired.iterator.clone(),
            origin.clone(),
        );
        if raises {
            self.implicit_raise_test(sequence, &origin)?;
        }
        Ok(self.note_generator_call(iterator, acquired.reserved))
    }

    /// The function an iterator of type `iterator` holds as its `next`, read
    /// once, when its walk begins; `None` where `next` is a method.
    pub(super) fn next_held_by(
        &mut self,
        sequence: NodeId,
        iterator: ValueId,
    ) -> Result<Option<ValueId>, Diagnostic> {
        let HirType::Managed(ManagedType::Object(ty)) = self.values[iterator.0 as usize].ty else {
            return Err(self.unsupported(sequence, "an iterator that is not an object"));
        };
        Ok(match self.stepping(sequence, ty)?.next {
            Entry::Method(..) => None,
            Entry::Held(held) => {
                self.stop_at_another_layout(sequence, iterator, ty)?;
                Some(self.held_function(
                    sequence,
                    iterator,
                    &held,
                    "undefined is not a function",
                )?)
            }
        })
    }

    /// The type of the function an iterator of type `iterator` holds as its
    /// `next`; `None` where that is a method. Emits nothing.
    pub(super) fn held_next(
        &mut self,
        sequence: NodeId,
        iterator: TypeId,
    ) -> Result<Option<HirType>, Diagnostic> {
        Ok(match self.stepping(sequence, iterator)?.next {
            Entry::Method(..) => None,
            Entry::Held(held) => Some(held.ty),
        })
    }

    /// The walk of an `iterator` object, by its `next()`: `held`, where it holds
    /// that as a value ([`Self::next_held_by`]). Emits nothing.
    pub(super) fn iterator_walk(
        &mut self,
        sequence: NodeId,
        iterator: ValueId,
        held: Option<ValueId>,
    ) -> Result<Walk, Diagnostic> {
        let HirType::Managed(ManagedType::Object(ty)) = self.values[iterator.0 as usize].ty else {
            return Err(self.unsupported(sequence, "an iterator that is not an object"));
        };
        let stepped = self.stepping(sequence, ty)?;
        let next = match (stepped.next, held) {
            (Entry::Method(callee, raises), _) => Next::Method {
                callee,
                raises,
                rest: stepped.rest,
            },
            (Entry::Held(_), Some(function)) => Next::Held(function),
            (Entry::Held(_), None) => {
                return Err(self.unsupported(sequence, "a walk whose `next` was not read"));
            }
        };
        Ok(Walk::Protocol {
            iterator,
            next,
            answer: stepped.answer,
            element: stepped.element,
        })
    }

    /// How an iterator of type `iterator_id` is stepped, and how its
    /// answers are read. Emits nothing.
    pub(super) fn stepping(
        &mut self,
        sequence: NodeId,
        iterator_id: TypeId,
    ) -> Result<Stepping, Diagnostic> {
        let next_member = MemberKey::named("next");
        let next = self.implicit_member(sequence, iterator_id, &next_member)?;
        let rest = match &next {
            Entry::Method(..) => self.implicit_next_rest(sequence, iterator_id, &next_member)?,
            Entry::Held(_) => None,
        };
        let several = match &next {
            Entry::Method(..) => self.answers_no_declaration_settles(iterator_id, &next_member),
            Entry::Held(_) => Vec::new(),
        };
        let Some(answer) = self.implicit_answer(iterator_id, &next_member) else {
            return Err(self.unsupported(sequence, "a `next()` whose result has no representation"));
        };
        let declared = self.member_return_type(iterator_id, &next_member.key);
        let (answer, element) = self.read_answers_as(sequence, (declared, answer), &several)?;
        Ok(Stepping {
            next,
            rest,
            answer,
            element,
        })
    }

    /// `m.keys()` in the head of a `for...of`, reduced to `m` and which slot to
    /// read.
    ///
    /// The receiver's **type** decides, never the method name. `xs.keys()` on
    /// an array yields indices where `m.keys()` on a table yields keys, so a
    /// fold that trusted the name would iterate the wrong thing quietly. Both
    /// are folded -- an array's counted loop already keeps the index the three
    /// spellings differ over, so it can answer all of them -- and the name is
    /// carried out as `forced` for [`Self::walk_of`] to hold against the arity.
    ///
    /// Carrying the name rather than deciding here is what lets
    /// `for (const pair of xs.entries())` build its pairs instead of silently
    /// walking elements: the fold has already replaced the call by then, so the
    /// name is all that says which sequence was written.
    pub(super) fn sequence_source(&self, sequence: NodeId) -> (NodeId, Option<&'static str>) {
        let plain = (sequence, None);
        let Some(site) = self.call_site(sequence) else {
            return plain;
        };
        if !site.arguments(self).is_empty() {
            return plain;
        }
        let callee = site.callee;
        if self.kind_of(callee) != Some(syntax::PROPERTY_ACCESS_EXPRESSION) {
            return plain;
        }
        let parts = self.children(callee);
        let [receiver, member] = parts.as_slice() else {
            return plain;
        };
        if !matches!(
            self.type_of(*receiver),
            Some(HirType::Managed(
                ManagedType::Map(_, _)
                    | ManagedType::Set(_)
                    | ManagedType::Array(_)
                    | ManagedType::Template
                    | ManagedType::View(_)
            ))
        ) {
            return plain;
        }
        match self.literal_name(*member).as_deref() {
            Some("keys") => (*receiver, Some("keys")),
            Some("values") => (*receiver, Some("values")),
            Some("entries") => (*receiver, Some("entries")),
            _ => plain,
        }
    }

    /// The walks that bind **two** names, which is a different question from
    /// which walk a sequence supports.
    ///
    /// Three sequences answer it and all three for the same reason: the pair
    /// the language says the element is never exists. A `Map` holds its keys
    /// and values in separate arrays and reads one of each; a `Set`'s
    /// `entries()` yields `[v, v]`, which node agrees is the same value twice;
    /// and an array's counted loop already keeps the index, so `xs.entries()`
    /// is that loop reading its own cursor. Building a pair per iteration to
    /// take apart immediately would be an allocation for nothing in each.
    ///
    /// `None` where the sequence is not one of the three, which leaves the
    /// arity refusal in [`Self::walk_of`] to say so.
    pub(super) fn pair_walk(ty: &HirType, forced: Option<&'static str>) -> Option<Walk> {
        match ty {
            // `for (const [k, v] of map)` and `of map.entries()` are the same
            // walk written two ways, which is why the bare form is admitted.
            HirType::Managed(ManagedType::Map(key, value))
                if matches!(forced, None | Some("entries")) =>
            {
                Some(Walk::Entries {
                    key: (**key).clone(),
                    value: (**value).clone(),
                    value_absent: Absent::Impossible,
                    value_read: "nts_map_value_at",
                })
            }
            HirType::Managed(ManagedType::Set(element)) if forced == Some("entries") => {
                Some(Walk::Entries {
                    key: (**element).clone(),
                    value: (**element).clone(),
                    value_absent: Absent::Impossible,
                    value_read: "nts_map_key_at",
                })
            }
            _ if forced == Some("entries") => Some(Walk::Counted {
                element: ty.indexed_element()?.clone(),
                binds: Binds::PositionAndElement,
            }),
            _ => None,
        }
    }

    pub(super) fn pair_walk_at(
        &self,
        sequence: NodeId,
        ty: &HirType,
        forced: Option<&'static str>,
    ) -> Option<Walk> {
        let mut walk = Self::pair_walk(ty, forced)?;
        if let Walk::Entries {
            value,
            value_absent,
            value_read: "nts_map_value_at",
            ..
        } = &mut walk
        {
            *value_absent = self.map_value_absence(sequence, value);
        }
        Some(walk)
    }

    /// Which walk a lowered sequence supports, or why it supports none.
    pub(super) fn walk_of(
        &mut self,
        sequence: NodeId,
        value: ValueId,
        forced: Option<&'static str>,
        binds: usize,
    ) -> Result<Walk, Diagnostic> {
        let ty = self.values[value.0 as usize].ty.clone();
        if binds == 2
            && let Some(walk) = self.pair_walk_at(sequence, &ty, forced)
        {
            return Ok(walk);
        }
        if binds != 1 {
            return Err(self.unsupported(
                sequence,
                &format!("a `for...of` binding {binds} names over this sequence"),
            ));
        }
        match (&ty, forced) {
            // A view walks by count exactly as an array does -- `length` and
            // an index, which is what `Walk::Counted` is. The loop it emits
            // reads through `ArrayGet`, and that already takes both.
            //
            // `values()` is the same walk written the other way, which is what
            // JavaScript says too. `entries()` is **not** here: its element is
            // the `[index, element]` pair, which is a walk of two values
            // (`pair_walk`), and a caller that asked for one is refused below
            // rather than walked over elements quietly.
            (
                HirType::Managed(ManagedType::Array(_) | ManagedType::View(_)),
                None | Some("values"),
            ) => Ok(Walk::Counted {
                element: ty.indexed_element().expect("array or view").clone(),
                binds: Binds::Element,
            }),
            // `keys()` yields the positions, so the walk's element *is* the
            // index and its type is a number rather than the array's.
            (HirType::Managed(ManagedType::Array(_) | ManagedType::View(_)), Some("keys")) => {
                Ok(Walk::Counted {
                    element: HirType::NUMBER,
                    binds: Binds::Position,
                })
            }
            (HirType::Managed(ManagedType::String), None) => Ok(Walk::Text),
            // A `Set`'s elements are its keys, so iterating one, its `keys()`
            // and its `values()` are the same walk -- which is what JavaScript
            // says too.
            (HirType::Managed(ManagedType::Set(element)), None | Some("keys" | "values")) => {
                Ok(Walk::Table {
                    read: "nts_map_key_at",
                    element: (**element).clone(),
                    absent: Absent::Impossible,
                })
            }
            (HirType::Managed(ManagedType::Map(key, _)), Some("keys")) => Ok(Walk::Table {
                read: "nts_map_key_at",
                element: (**key).clone(),
                absent: Absent::Impossible,
            }),
            (HirType::Managed(ManagedType::Map(_, value)), Some("values")) => Ok(Walk::Table {
                read: "nts_map_value_at",
                element: (**value).clone(),
                absent: self.map_value_absence(sequence, value),
            }),
            // Iterating a `Map` itself yields a `[key, value]` pair, which is a
            // walk of two values (`pair_walk`): a caller that wants one builds
            // the pair.
            (HirType::Managed(ManagedType::Map(_, _)), None) => Err(self.unsupported(
                sequence,
                "a walk over a `Map` that takes one value, where its elements are \
                 `[key, value]` pairs",
            )),
            // A user type that declares `[Symbol.iterator]`. Last, so every
            // built-in above keeps its own walk: an array is a counted loop and
            // a `Map` is a table read, and routing either through the protocol
            // would allocate an iterator to arrive at the same elements.
            // A generator, recognised by the type its call produced: the frame
            // ids are their own part of the synthetic space, so nothing else
            // can be mistaken for one.
            (HirType::Managed(ManagedType::Object(ty)), None)
                if crate::hir::is_generator_frame(*ty) =>
            {
                self.generator_walk(sequence, value)
            }
            // A generator that arrived rather than being made here, which is
            // typed as the abstract generator and not as any one frame. It has
            // to come before the protocol walk below: `Generator<T, …>` does
            // declare a `[Symbol.iterator]`, so that arm would match and build
            // an iterator for a value that is resumed rather than `next`ed.
            (HirType::Managed(ManagedType::Object(ty)), None)
                if abstract_generator_kind(self.snapshot, *ty).is_some() =>
            {
                self.generator_walk(sequence, value)
            }
            (HirType::Managed(ManagedType::Object(ty)), None)
                if self
                    .well_known_property_key(*ty, nts_semantic_schema::WellKnownSymbol::Iterator)
                    .is_some() =>
            {
                let ty = *ty;
                self.protocol_walk(sequence, value, ty)
            }
            // A Windows Runtime vector, whose `[Symbol.iterator]` names the
            // two methods it is walked by (`@ntsIterate get_Size GetAt`).
            (HirType::NativePointer(_), None) if self.native_iteration(sequence).is_some() => {
                self.native_walk(sequence)
            }
            // A collection a binding implements, which lib.dom declares
            // iterable and the binding spells as `length` and `item`.
            (HirType::NativePointer(_), None) if self.delegated_collection(sequence).is_some() => {
                self.delegated_walk(sequence)
            }
            (_, Some(method)) => Err(self.unsupported(
                sequence,
                &format!("`{method}()` on this type, which needs the iteration protocol"),
            )),
            _ => {
                let named = self
                    .snapshot
                    .node_types
                    .get(&sequence)
                    .map(|ty| describe(self.snapshot, *ty));
                Err(self.unsupported(
                    sequence,
                    &match named {
                        Some(what) => format!("a `for...of` over {what}"),
                        None => "a `for...of` over something with no iteration".to_owned(),
                    },
                ))
            }
        }
    }

    /// What a Windows Runtime sequence's `[Symbol.iterator]` says it is walked
    /// by: a vector's two methods, `@ntsIterate get_Size GetAt`, or an
    /// iterable's one, `@ntsIterate First`, found on the sequence's type.
    fn native_iteration(&self, sequence: NodeId) -> Option<Vec<String>> {
        let ty = self.snapshot.node_types.get(&sequence).copied()?;
        let tag = self
            .members_of(ty, |key| {
                self.snapshot
                    .key_is_well_known(key, nts_semantic_schema::WellKnownSymbol::Iterator)
            })
            .into_iter()
            .find_map(|property| {
                let native = self.node(property.declaration?).native.as_deref()?;
                native.iterate.clone()
            })?;
        let words: Vec<String> = tag.split_whitespace().map(str::to_owned).collect();
        matches!(words.len(), 1 | 2).then_some(words)
    }

    /// Every property of `ty` a predicate accepts by name, through each part
    /// of an intersection: an instantiation's members are its parts'.
    fn members_of(
        &self,
        ty: TypeId,
        wanted: impl Fn(&PropertyKey) -> bool,
    ) -> Vec<&nts_semantic_schema::PropertyRecord> {
        let mut found = Vec::new();
        let mut pending = vec![ty];
        while let Some(ty) = pending.pop() {
            match self
                .snapshot
                .types
                .get(ty.0 as usize)
                .map(|record| &record.kind)
            {
                Some(TypeKind::Intersection(parts)) => pending.extend(parts.iter().copied()),
                Some(TypeKind::Object { properties }) => {
                    found.extend(properties.iter().filter(|p| wanted(&p.name)));
                }
                _ => {}
            }
        }
        found
    }

    /// [`Walk::Native`] for a sequence [`Self::native_iteration`] answered
    /// for: each method's declaration and the signature the instantiation
    /// gives it -- an iterable's iterator methods read from what `First`
    /// answers -- and the element the walk reads.
    fn native_walk(&mut self, sequence: NodeId) -> Result<Walk, Diagnostic> {
        let refuse = |this: &Self| {
            this.unsupported(sequence, "a `for...of` over a Windows Runtime sequence whose `@ntsIterate` names no method it declares")
        };
        let words = self
            .native_iteration(sequence)
            .ok_or_else(|| refuse(self))?;
        let ty = self
            .snapshot
            .node_types
            .get(&sequence)
            .copied()
            .ok_or_else(|| refuse(self))?;
        let method = |this: &Self, on: TypeId, name: &str| this.walk_method(on, name);
        let (by, read) = match words.as_slice() {
            [size, at] => {
                let size = method(self, ty, size).ok_or_else(|| refuse(self))?;
                let at = method(self, ty, at).ok_or_else(|| refuse(self))?;
                let read = at.2.return_type;
                (NativeBy::Vector(Box::new(VectorMethods { size, at })), read)
            }
            [first] => {
                let first = method(self, ty, first).ok_or_else(|| refuse(self))?;
                let iterator = first.2.return_type;
                let on = |this: &Self, name: &str| {
                    method(this, iterator, name).ok_or_else(|| refuse(this))
                };
                let has = on(self, "get_HasCurrent")?;
                let current = on(self, "get_Current")?;
                let advance = on(self, "MoveNext")?;
                let read = current.2.return_type;
                (
                    NativeBy::Iterator(Box::new(IteratorMethods {
                        first,
                        has,
                        current,
                        advance,
                    })),
                    read,
                )
            }
            _ => return Err(refuse(self)),
        };
        let element = self.represent(read).ok_or_else(|| {
            self.unsupported(
                sequence,
                "a Windows Runtime sequence whose element has no representation",
            )
        })?;
        Ok(Walk::Native(Box::new(NativeWalk {
            by,
            element,
            site: sequence,
            narrows: false,
        })))
    }

    /// A walk whose elements are read as the program's type for them
    /// (`NativeWalk::narrows`), given the one name the loop binds: that name's
    /// type, where it is a handle below what the walk reads. Any other head
    /// keeps the walk's own element, and binding it says what does not fit.
    fn element_as_declared(&self, mut walk: Walk, head: &Head) -> Walk {
        if let Walk::Native(native) = &mut walk
            && native.narrows
            && let Head::InOrder(names) = head
            && let [Some(name)] = names.as_slice()
            && let Some(declared) = self.type_of(*name)
            && Self::host_downcast(&native.element, &declared)
        {
            native.element = declared;
        }
        walk
    }

    /// Whether a host handle of type `from` may be read as `to`, a kind of it
    /// along its declared chain: the downcast a binding's lib.dom type
    /// licenses (`narrowed`, `bridges::trusted_downcast`).
    pub(super) fn host_downcast(from: &HirType, to: &HirType) -> bool {
        let handle = |ty: &HirType| match ty {
            HirType::NativePointer(crate::hir::native::Pointee::Opaque(handle))
                if matches!(handle.family, crate::hir::native::Family::Host(_)) =>
            {
                Some(handle.clone())
            }
            _ => None,
        };
        matches!((handle(from), handle(to)), (Some(from), Some(to)) if to.upcasts_to(&from))
    }

    /// A method of `on` a [`Walk::Native`] calls, `this` first among its
    /// parameters as a native call takes it.
    pub(super) fn walk_method(&self, on: TypeId, name: &str) -> Option<NativeMethod> {
        let property = self
            .members_of(on, |member| member.is_name(name))
            .into_iter()
            .next()?;
        let declaration = property.declaration?;
        let TypeKind::Function(signature) = self.snapshot.types.get(property.ty.0 as usize)?.kind
        else {
            return None;
        };
        let mut signature = self.snapshot.signatures.get(signature.0 as usize)?.clone();
        let this_type = signature.this_type?;
        signature.parameters.insert(
            0,
            nts_semantic_schema::ParameterRecord {
                name: "this".to_owned(),
                ty: this_type,
                optional: false,
                rest: false,
            },
        );
        Some((name.to_owned(), declaration, signature))
    }

    /// The `length` and `item` a collection a binding implements is walked
    /// by -- `NodeList`'s, `HTMLCollection`'s, `DOMTokenList`'s -- where the
    /// program's type for it is lib.dom's (`NodeListOf<Element>`, which
    /// `querySelectorAll` returns): the bound type and the two methods.
    pub(super) fn delegated_collection(
        &self,
        sequence: NodeId,
    ) -> Option<(TypeId, NativeMethod, NativeMethod)> {
        let bound = self.delegated_type(*self.snapshot.node_types.get(&sequence)?)?;
        Some((
            bound,
            self.walk_method(bound, "_get_length")?,
            self.walk_method(bound, "item")?,
        ))
    }

    /// [`Walk::Native`] over a collection a binding implements
    /// ([`Self::delegated_collection`]), as `%Array.prototype.values%` walks an
    /// array-like: `item(i)` while `i < length`, the length read again each
    /// turn -- so a live list a loop body changes is seen changed, as page
    /// script sees it. The element is what `item` answers, read as the loop
    /// variable's type ([`Self::element_as_declared`]): lib.dom says what a
    /// `NodeListOf<HTMLLIElement>` holds, as its event maps say what a
    /// listener is passed, and as `narrowed` reads `item(0)` of one.
    pub(super) fn delegated_walk(&mut self, sequence: NodeId) -> Result<Walk, Diagnostic> {
        let Some((_, size, at)) = self.delegated_collection(sequence) else {
            return Err(self.unsupported(
                sequence,
                "a `for...of` over a bound collection with no `length` and `item`",
            ));
        };
        let element = self.represent(at.2.return_type).ok_or_else(|| {
            self.unsupported(
                sequence,
                "a bound collection whose `item` answers a type with no representation",
            )
        })?;
        Ok(Walk::Native(Box::new(NativeWalk {
            by: NativeBy::Vector(Box::new(VectorMethods { size, at })),
            element,
            site: sequence,
            narrows: true,
        })))
    }

    /// A call of one of a [`Walk::Native`]'s methods on the vector or the
    /// iterator, its HRESULT checked.
    pub(super) fn call_native_walk(
        &mut self,
        site: NodeId,
        (name, declaration, signature): &NativeMethod,
        vector: ValueId,
        arguments: Vec<ValueId>,
    ) -> Result<ValueId, Diagnostic> {
        let callee = self.native_callee(site, Some(*declaration), name.clone(), signature)?;
        let Callee::Native(target) = &callee else {
            return Err(self.unsupported(
                site,
                "a Windows Runtime vector's method that is not a native call",
            ));
        };
        let target = target.clone();
        let count = arguments.len();
        // The cursor is a number; the slot takes what its declaration says.
        let arguments = arguments
            .into_iter()
            .enumerate()
            .map(|(at, argument)| match target.parameters.get(at + 1) {
                Some(parameter) => self.coerce(argument, &parameter.representation(), site),
                None => Ok(argument),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let (args, lent) = self.native_arguments(site, &target, arguments, count, Some(vector))?;
        // The method's own type: the call is not the sequence's node, whose
        // type the checker gave the whole collection.
        let returns = self.represent(signature.return_type);
        self.finish_call_typed(site, callee, args, lent, Some(*declaration), returns)
    }

    /// The cursor of a `for...of`, moved on by one element.
    ///
    /// Built in the loop's latch, which is where `continue` lands.
    pub(super) fn advance(
        &mut self,
        walk: &Walk,
        sequence: ValueId,
        at: ValueId,
        origin: &Origin,
    ) -> Result<ValueId, Diagnostic> {
        // An iterator steps by `MoveNext`, whose answer -- whether there is a
        // current element now -- is the next cursor.
        if let Walk::Native(native) = walk
            && let NativeBy::Iterator(methods) = &native.by
        {
            let moved =
                self.call_native_walk(native.site, &methods.advance, sequence, Vec::new())?;
            return self.cursor_of_presence(moved, native.site, origin);
        }
        Ok(match walk {
            // The protocol advances itself: `next()` moves the iterator, and
            // there is no cursor for a latch to step. `lower_for_of` gives it
            // `Step::None` for exactly this reason, so nothing reaches here.
            Walk::Protocol { .. } | Walk::Generator { .. } => {
                unreachable!("a cursorless walk has no cursor; its step is `Step::None`")
            }
            Walk::Counted { .. } | Walk::Native(_) => {
                let one = self.push(OpKind::ConstFloat(1.0), HirType::NUMBER, origin.clone());
                self.push(
                    OpKind::Binary {
                        op: BinOp::Add,
                        lhs: at,
                        rhs: one,
                    },
                    HirType::NUMBER,
                    origin.clone(),
                )
            }
            // The width is asked for again rather than carried out of the body.
            // It is a pure read of two code units, and carrying it would mean a
            // second loop-carried name existing only to cross one block edge.
            Walk::Text => {
                let width = self.call_runtime(
                    "nts_str_point_width",
                    vec![sequence, at],
                    HirType::NUMBER,
                    origin,
                );
                self.push(
                    OpKind::Binary {
                        op: BinOp::Add,
                        lhs: at,
                        rhs: width,
                    },
                    HirType::NUMBER,
                    origin.clone(),
                )
            }
            Walk::Table { .. } | Walk::Entries { .. } => {
                let one = self.push(OpKind::ConstInt(1), TABLE_CURSOR, origin.clone());
                let after = self.push(
                    OpKind::Binary {
                        op: BinOp::Add,
                        lhs: at,
                        rhs: one,
                    },
                    TABLE_CURSOR,
                    origin.clone(),
                );
                self.call_runtime("nts_map_next", vec![sequence, after], TABLE_CURSOR, origin)
            }
        })
    }

    /// The element a cursor is currently on.
    #[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
    pub(super) fn read_element(
        &mut self,
        walk: &Walk,
        sequence: ValueId,
        at: ValueId,
        origin: &Origin,
    ) -> Result<Vec<ValueId>, Diagnostic> {
        // A table read comes back erased, because that is what the table
        // stores. Where the element type is concrete the payload is read back
        // here, so the body sees a `Socket` rather than sixteen bytes -- as a
        // claim: the view's element type licenses nothing, since a wider
        // alias may have stored anything, and preparation resolves it from
        // the contents proof (`hir::claims`).
        let unerased = |lower: &mut Self, slot: ValueId, want: &HirType, absent| {
            if *want == HirType::Erased {
                slot
            } else if crate::hir::claims::claimed_tag(want).is_some() {
                lower.push(
                    OpKind::claimed_unerase_or_absent(slot, absent),
                    want.clone(),
                    origin.clone(),
                )
            } else {
                // A counted handle is its family's tag, which `Unerase` checks.
                lower.push(OpKind::unerase(slot), want.clone(), origin.clone())
            }
        };
        // A counted walk, which may hand back the position, the element, or
        // both. Here rather than in the single-value match below because
        // `entries()` produces two, exactly as the `Map` case does.
        if let Walk::Counted { element, binds } = walk {
            let element = element.clone();
            let binds = *binds;
            // Checked: the length was read once and the bounds pass is what
            // proves the index inside it.
            let read = |lower: &mut Self| {
                lower.push(
                    OpKind::ArrayGet {
                        array: sequence,
                        index: at,
                        checked: true,
                    },
                    element.clone(),
                    origin.clone(),
                )
            };
            return Ok(match binds {
                Binds::Element => vec![read(self)],
                Binds::Position => vec![at],
                Binds::PositionAndElement => vec![at, read(self)],
            });
        }
        if let Walk::Native(native) = walk {
            let mut element = match &native.by {
                NativeBy::Vector(methods) => {
                    self.call_native_walk(native.site, &methods.at, sequence, vec![at])?
                }
                NativeBy::Iterator(methods) => {
                    self.call_native_walk(native.site, &methods.current, sequence, Vec::new())?
                }
            };
            if native.narrows
                && Self::host_downcast(&self.values[element.0 as usize].ty, &native.element)
            {
                element = self.push(
                    OpKind::Convert(element),
                    native.element.clone(),
                    origin.clone(),
                );
            }
            return Ok(vec![element]);
        }
        if let Walk::Entries {
            key,
            value,
            value_absent,
            value_read,
        } = walk
        {
            let k = self.call_runtime(
                "nts_map_key_at",
                vec![sequence, at],
                HirType::Erased,
                origin,
            );
            let k = unerased(self, k, key, Absent::Impossible);
            let v = self.call_runtime(value_read, vec![sequence, at], HirType::Erased, origin);
            let v = unerased(self, v, value, *value_absent);
            return Ok(vec![k, v]);
        }
        Ok(vec![match walk {
            // Handled above, with the other walks that read their own cursor.
            Walk::Counted { .. } | Walk::Native(_) => {
                unreachable!("a counted walk answered already")
            }
            Walk::Table {
                read,
                element,
                absent,
            } => {
                let slot = self.call_runtime(read, vec![sequence, at], HirType::Erased, origin);
                unerased(self, slot, element, *absent)
            }
            Walk::Text => {
                let width = self.call_runtime(
                    "nts_str_point_width",
                    vec![sequence, at],
                    HirType::NUMBER,
                    origin,
                );
                let end = self.push(
                    OpKind::Binary {
                        op: BinOp::Add,
                        lhs: at,
                        rhs: width,
                    },
                    HirType::NUMBER,
                    origin.clone(),
                );
                self.call_runtime(
                    "nts_str_slice",
                    vec![sequence, at, end],
                    HirType::Managed(ManagedType::String),
                    origin,
                )
            }
            // Handled above, before this match: it is the one shape that reads
            // more than a single value.
            Walk::Entries { .. } => unreachable!("entries reads two and returned already"),
            Walk::Protocol { .. } | Walk::Generator { .. } => {
                unreachable!("a cursorless walk reads its element from the step")
            }
        }])
    }

    /// What a `for...of` head binds.
    ///
    /// One identifier is the ordinary case. An array pattern is
    /// `for (const [k, v] of map)`, whose two names are the two values the walk
    /// over a table produces -- positional, and read directly rather than
    /// through a pair object that would be built only to be taken apart.
    ///
    /// An **object** pattern is not positional. `for (const { x, y } of points)`
    /// binds by property name off the one value the walk produces, which is
    /// what [`Self::bind_pattern`] already does for `const { x, y } = p` --
    /// renames, nesting and all. It was refused here only because this returned
    /// names in order, and an order is the one thing an object pattern does not
    /// have.
    /// The binding pattern of a `for...of` head, of the kind asked for.
    ///
    /// One lookup, because [`Self::for_of_head`] finds it to read the names out
    /// and the caller finds it again to hand the whole pattern over when the
    /// sequence turns out not to be a `Map`.
    fn for_of_pattern(&self, initializer: NodeId, kind: u16) -> Option<NodeId> {
        self.children(initializer)
            .into_iter()
            .find(|child| self.kind_of(*child) == Some(syntax::VARIABLE_DECLARATION))
            .into_iter()
            .flat_map(|declaration| self.children(declaration))
            .find(|part| self.kind_of(*part) == Some(kind))
    }

    /// Which of `[a, b]`'s two readings this sequence asks for.
    ///
    /// **Over a walk of pairs the names are its two values**
    /// ([`Self::pair_walk`]): a `Map`'s key and value, or an index and its
    /// element. There is no pair object to take apart, which is what
    /// [`Head::InOrder`] says, and a name the brackets leave out is a hole:
    /// `[k]` binds the key and nothing else. **Over anything else** the walk
    /// produces one value per step and the brackets are an ordinary
    /// destructuring of it, exactly as `const [a, b] = pair` is.
    ///
    /// [`Self::for_of_head`] cannot tell them apart -- the pattern is identical
    /// in both and the difference is entirely in what is being walked -- so it
    /// is asked here, of the *lowered* sequence, which is also after
    /// `m.entries()` has been folded back to `m`. Whether brackets were written
    /// is asked too, since `const x` and `const [x]` both arrive as one name.
    fn head_for_the_sequence(
        &mut self,
        head: Head,
        initializer: NodeId,
        sequence: ValueId,
        forced: Option<&'static str>,
    ) -> Head {
        let mut names = match head {
            Head::InOrder(names) => names,
            Head::Pattern(pattern)
                if Self::pair_walk(&self.values[sequence.0 as usize].ty, forced).is_some() =>
            {
                return self
                    .pattern_halves(pattern)
                    .map_or(Head::Pattern(pattern), Head::Halves);
            }
            head => return head,
        };
        let Some(pattern) = self.for_of_pattern(initializer, syntax::ARRAY_BINDING_PATTERN) else {
            return Head::InOrder(names);
        };
        if Self::pair_walk(&self.values[sequence.0 as usize].ty, forced).is_none() {
            return Head::Pattern(pattern);
        }
        while names.len() < 2 {
            names.push(None);
        }
        Head::InOrder(names)
    }

    /// The two elements of an array pattern that only takes a pair apart: no
    /// default and no rest, which ask the pair itself.
    fn pattern_halves(&self, pattern: NodeId) -> Option<[Option<NodeId>; 2]> {
        let elements = self.children(pattern);
        if self.kind_of(pattern) != Some(syntax::ARRAY_BINDING_PATTERN) || elements.len() > 2 {
            return None;
        }
        let mut halves = [None; 2];
        for (half, element) in halves.iter_mut().zip(elements) {
            match self.children(element).as_slice() {
                [] => {}
                [bound] => *half = Some(*bound),
                _ => return None,
            }
        }
        Some(halves)
    }

    /// The type of the pair a head takes whole, where it takes one: a bare
    /// name's, or its pattern's or target's.
    fn pair_type_of(&mut self, id: NodeId, head: &Head) -> Result<HirType, Diagnostic> {
        let at = match head {
            Head::InOrder(names) => names.first().copied().flatten(),
            Head::Halves(_) => None,
            Head::Pattern(at) | Head::Assign(at) => Some(*at),
        };
        at.and_then(|at| self.type_of(at)).ok_or_else(|| {
            self.unsupported(
                id,
                "a `for...of` over pairs whose own type has no representation",
            )
        })
    }

    fn for_of_head(&self, initializer: NodeId) -> Result<Head, Diagnostic> {
        let Some(declaration) = self
            .children(initializer)
            .into_iter()
            .find(|child| self.kind_of(*child) == Some(syntax::VARIABLE_DECLARATION))
        else {
            // **No declaration is not an error, it is the other form.**
            // `for (v of xs)` assigns to something that already exists, which
            // the language allows for any assignment target. The head *is* the
            // target here rather than containing one.
            return Ok(Head::Assign(initializer));
        };
        let parts = self.children(declaration);
        if let Some(name) = parts
            .iter()
            .copied()
            .find(|part| self.kind_of(*part) == Some(syntax::IDENTIFIER))
        {
            return Ok(Head::InOrder(vec![Some(name)]));
        }
        if let Some(pattern) = parts
            .iter()
            .copied()
            .find(|part| self.kind_of(*part) == Some(syntax::OBJECT_BINDING_PATTERN))
        {
            return Ok(Head::Pattern(pattern));
        }
        let pattern = parts
            .iter()
            .copied()
            .find(|part| self.kind_of(*part) == Some(syntax::ARRAY_BINDING_PATTERN))
            .ok_or_else(|| self.unsupported(initializer, "a `for...of` binding of this shape"))?;

        let mut names = Vec::new();
        for element in self.children(pattern) {
            if self.kind_of(element) != Some(syntax::BINDING_ELEMENT) {
                return Err(self.unsupported(element, "a hole in a destructuring pattern"));
            }
            // A name and nothing else. A default carries an initializer, a rest
            // a `...`, and a nested pattern a pattern -- each arrives as a
            // second child.
            let inner = self.children(element);
            // **An elision is a binding element with no children**, which is
            // how `for (const [, v] of m)` -- the way a `Map`'s values are
            // iterated -- reaches here. It binds nothing and still occupies a
            // position, so it is kept as a `None` rather than dropped: the
            // count is what says `v` is the *second* element.
            if inner.is_empty() {
                names.push(None);
                continue;
            }
            // **An element that is more than a name says which reading this
            // is**, rather than being a shape to refuse. A default, a rest or a
            // nested pattern cannot be one of a walk's positional values -- a
            // `Map` hands over a key and a value and there is nothing to
            // default or gather -- so the brackets must be an ordinary
            // destructuring of the single element the walk produces, which is
            // exactly what `Head::Pattern` means and what `bind_pattern`
            // already does for `const [first, ...tail] = xs`.
            //
            // Refusing here instead made the same pattern work in a
            // declaration and fail in a head: `for (const [head, ...tail] of
            // rows)` was `a destructuring element that is more than a name`,
            // which is a true sentence about the reading it was not.
            //
            // Over a `Map` the pair is built for it (`pair_type_of`).
            let [name] = inner.as_slice() else {
                return Ok(Head::Pattern(pattern));
            };
            if self.kind_of(*name) != Some(syntax::IDENTIFIER) {
                return Ok(Head::Pattern(pattern));
            }
            names.push(Some(*name));
        }
        Ok(Head::InOrder(names))
    }

    /// Every symbol a binding pattern declares, however deeply.
    ///
    /// The loop needs them so that a name the head binds is not mistaken for one
    /// the body carries round.
    fn pattern_symbols(&self, pattern: NodeId, into: &mut Vec<u32>) {
        for child in self.children(pattern) {
            match self.kind_of(child) {
                Some(syntax::IDENTIFIER) => {
                    if let Some(symbol) = self.node(child).symbol {
                        into.push(symbol.0);
                    }
                }
                _ => self.pattern_symbols(child, into),
            }
        }
    }

    /// Give a `for...of` head the values the walk produced.
    ///
    /// Names take them in order. A pattern takes the one value there is and
    /// goes through [`Self::bind_pattern`], the same function a declaration
    /// uses, so a rename or a nested pattern needs nothing here.
    /// **The head assigns too**, so what it writes is loop-carried.
    ///
    /// `for (v of xs) { s += v }` writes `v` once per iteration and the body
    /// may never mention it, so `assigned_symbols(body)` does not see it -- and
    /// a value written in the loop and read after it has to be carried like any
    /// other. It showed as `NotDominated`, not as a wrong answer.
    ///
    /// Only names already bound here. `for (o.k of xs)` writes through a place
    /// that outlives the loop on its own, and a module-scope global is storage
    /// rather than a carried value.
    fn carry_what_the_head_assigns(&self, head: &Head, carried: &mut Vec<u32>) {
        let Head::Assign(target) = head else {
            return;
        };
        let mut written = Vec::new();
        self.names_written_by(*target, &mut written);
        // **And anything the head's defaults assign.** `for ([a = (flag = 1)]
        // of xss)` writes `flag` inside the loop, on the iterations where the
        // element is absent -- so it is carried for the same reason `a` is, and
        // for a reason `names_written_by` cannot see: it collects *targets*,
        // and this is an assignment in an expression. `assigned_symbols` is the
        // walk that finds those, and it finds nothing for a bare name, so the
        // two are complementary rather than redundant.
        self.assigned_symbols(*target, &mut written);
        for symbol in written {
            if self.bindings.contains_key(&symbol) && !carried.contains(&symbol) {
                carried.push(symbol);
            }
        }
    }

    /// Every name a `for (… of …)` head writes to, as symbols.
    ///
    /// A bare `v` writes one; `[a, b]` and `{ a, b }` write several. Collected
    /// by walking the target rather than through `assigned_symbols`, which
    /// looks for assignment *expressions* -- the head is a target, not an
    /// assignment, so that walk finds nothing and the loop left every one of
    /// these behind. It showed as `NotDominated`, a value written inside the
    /// loop and read after it, rather than as a wrong answer.
    fn names_written_by(&self, target: NodeId, into: &mut Vec<u32>) {
        match self.kind_of(target) {
            Some(syntax::IDENTIFIER) => {
                if let Some(symbol) = self.node(target).symbol {
                    into.push(symbol.0);
                }
            }
            Some(syntax::ARRAY_LITERAL_EXPRESSION | syntax::OBJECT_LITERAL_EXPRESSION) => {
                for child in self.children(target) {
                    self.names_written_by(child, into);
                }
            }
            // The name child of a shorthand is the binding it writes.
            _ => {
                for child in self.children(target) {
                    if self.kind_of(child) == Some(syntax::IDENTIFIER) {
                        self.names_written_by(child, into);
                    }
                }
            }
        }
    }

    pub(super) fn bind_head(
        &mut self,
        id: NodeId,
        head: &Head,
        symbols: &[Option<u32>],
        values: Vec<ValueId>,
    ) -> Result<(), Diagnostic> {
        match head {
            Head::InOrder(names) => {
                for ((name, symbol), value) in names.iter().zip(symbols).zip(values) {
                    // A hole consumed its position above and binds nothing.
                    if let (Some(name), Some(symbol)) = (name, symbol) {
                        self.bind_head_name(id, *name, *symbol, value)?;
                    }
                }
                Ok(())
            }
            Head::Halves(halves) => {
                for (half, value) in halves.iter().zip(values) {
                    let Some(half) = *half else { continue };
                    if self.kind_of(half) == Some(syntax::IDENTIFIER) {
                        let symbol = self.node(half).symbol.ok_or_else(|| {
                            self.unsupported(half, "a `for...of` name with no symbol")
                        })?;
                        self.bind_head_name(id, half, symbol.0, value)?;
                    } else {
                        let scope = self.head_pattern_scope(half);
                        self.bind_pattern(half, value, scope)?;
                    }
                }
                Ok(())
            }
            Head::Pattern(pattern) => {
                let [element] = values.as_slice() else {
                    return Err(self.unsupported(id, "a `for...of` pattern over a walk of pairs"));
                };
                let (pattern, element) = (*pattern, *element);
                let scope = self.head_pattern_scope(pattern);
                self.bind_pattern(pattern, element, scope)
            }
            // The same write an assignment statement makes, once per iteration
            // -- including when the target is a **destructuring pattern**.
            //
            // `for ([a, b] of pairs)` writes through an array *literal* used as
            // an assignment target, which `assign_pattern` already handles for
            // `[a, b] = p`; `place_of` does not, and refused it as `assignment
            // to a computed target` -- 31 of the 36 files this form appears in.
            // Routed to the same function rather than taught the shape twice.
            Head::Assign(target) => {
                let [element] = values.as_slice() else {
                    return Err(self.unsupported(id, "a `for...of` target over a walk of pairs"));
                };
                let (target, element) = (*target, *element);
                if matches!(
                    self.kind_of(target),
                    Some(syntax::ARRAY_LITERAL_EXPRESSION | syntax::OBJECT_LITERAL_EXPRESSION)
                ) {
                    return self.assign_pattern(target, element);
                }
                let place = self.place_of(target)?;
                self.write_place(target, &place, element)?;
                Ok(())
            }
        }
    }

    /// Give one name a `for...of` or `for...in` head declares its value. A
    /// `var` at module scope is the module's global, which every function
    /// reads: the head stores it there, as a `var` statement does, rather than
    /// binding a local of the module's evaluation that nothing else sees.
    fn bind_head_name(
        &mut self,
        loop_node: NodeId,
        name: NodeId,
        symbol: u32,
        value: ValueId,
    ) -> Result<(), Diagnostic> {
        if let Some(caught) = self.for_each_catch_binding(loop_node) {
            let place = self.place_for_symbol(name, SymbolId(caught))?;
            return self.write_place(name, &place, value);
        }
        if let Some(declaration) = self.ancestor(name, syntax::VARIABLE_DECLARATION) {
            let kind = self.declaration_kind(declaration);
            if let Some(place) = self.binding_a_var_writes(kind, declaration, name)? {
                return self.write_place(name, &place, value);
            }
        }
        let value = match self.javascript_binding_storage(symbol) {
            Some(storage) => self.coerce_from(value, &storage, name, name)?,
            None => value,
        };
        self.bindings.insert(symbol, value);
        Ok(())
    }

    /// Where a pattern in a loop's head stores what it takes apart: the
    /// module's globals for a `var` at module scope, as [`Self::bind_head_name`]
    /// does for a name.
    fn head_pattern_scope(&self, pattern: NodeId) -> PatternScope {
        match self.ancestor(pattern, syntax::VARIABLE_DECLARATION) {
            Some(declaration) if self.is_walk_var_declaration(declaration) => PatternScope::WalkVar,
            _ => PatternScope::Local,
        }
    }

    pub(super) fn is_walk_var_declaration(&self, at: NodeId) -> bool {
        let declaration = if self.kind_of(at) == Some(syntax::BINDING_ELEMENT) {
            self.ancestor(at, syntax::VARIABLE_DECLARATION)
        } else {
            Some(at)
        };
        declaration.is_some_and(|at| {
            self.kind_of(at) == Some(syntax::VARIABLE_DECLARATION)
                && self.declaration_kind(at) == VariableKind::Var
                && super::initialization::head_source_of(self, at).is_some()
        })
    }

    pub(super) fn is_walk_var(&self, symbol: u32) -> bool {
        // Compiler-created bindings have no source declaration.
        self.snapshot
            .symbols
            .get(symbol as usize)
            .is_some_and(|record| {
                record
                    .declarations
                    .iter()
                    .any(|&at| self.is_walk_var_declaration(at))
            })
    }

    /// The identifiers a walk writes into its enclosing function or module.
    fn walk_var_names(&self, walk: NodeId) -> Vec<NodeId> {
        let Some((_, [head, _, _])) = for_each_parts(self, walk) else {
            return Vec::new();
        };
        let Some(declaration) = self
            .children(head)
            .first()
            .copied()
            .filter(|&at| self.is_walk_var_declaration(at))
        else {
            return Vec::new();
        };
        let Some([Some(name), ..]) = self.child_slots::<4>(declaration) else {
            return Vec::new();
        };
        if self.kind_of(name) == Some(syntax::IDENTIFIER) {
            return vec![name];
        }
        let mut names = Vec::new();
        self.pattern_names(name, &mut names);
        names
    }

    pub(super) fn note_walk_var_writes(&self, walk: NodeId, written: &mut Vec<u32>) {
        for name in self.walk_var_names(walk) {
            if let Some(symbol) = self.node(name).symbol
                && self.bindings.contains_key(&symbol.0)
                && !written.contains(&symbol.0)
            {
                written.push(symbol.0);
            }
        }
    }

    pub(super) fn walk_var_storage(&self, symbol: u32) -> Option<HirType> {
        let value = *self.bindings.get(&symbol)?;
        (self.values[value.0 as usize].ty == HirType::Erased && self.is_walk_var(symbol))
            .then_some(HirType::Erased)
    }

    /// Create the function's bindings before evaluating its statements. A walk
    /// may never run, and its source can itself read the hoisted name.
    pub(super) fn hoist_walk_vars(&mut self, body: NodeId) {
        let Some(owner) = self.syntactic_parent(body) else {
            return;
        };
        if !(super::names_a_body(self.kind_of(owner))
            || self.kind_of(owner) == Some(syntax::CONSTRUCTOR))
        {
            return;
        }
        let mut pending = self.children(body);
        while let Some(at) = pending.pop() {
            let kind = self.kind_of(at);
            if (super::names_a_body(kind) && !super::initialization::inline_executor(self, at))
                || kind == Some(syntax::CONSTRUCTOR)
                || kind.is_some_and(super::declares_a_class)
            {
                continue;
            }
            if matches!(
                kind,
                Some(syntax::FOR_IN_STATEMENT | syntax::FOR_OF_STATEMENT)
            ) {
                self.hoist_walk_head(at);
            }
            pending.extend(self.node(at).children.iter().rev().copied());
        }
    }

    fn hoist_walk_head(&mut self, walk: NodeId) {
        for name in self.walk_var_names(walk) {
            if let Some(symbol) = self.node(name).symbol
                && !self.bindings.contains_key(&symbol.0)
                && !self.is_a_global(symbol.0)
            {
                let origin = self.origin(name);
                let initial = self.push(OpKind::ConstUndefined, HirType::Erased, origin);
                let binding = self.open_cell(symbol.0, initial, name);
                self.bindings.insert(symbol.0, binding);
            }
        }
    }

    /// An isolated write probe needs the types at each position of a tuple,
    /// even when the sequence's union of distinct tuple literals is erased.
    /// Reuse a layout only when every fresh row has the same field types.
    /// The witness supplies no element values or iteration count to lowering.
    fn probe_tuple_walk(&mut self, sequence: NodeId) -> Option<Result<ValueId, Diagnostic>> {
        let literal = self.through_assertions(sequence);
        if self.kind_of(literal) != Some(syntax::ARRAY_LITERAL_EXPRESSION) {
            return None;
        }
        let rows = self.children(literal);
        let row_type = |row| {
            (self.kind_of(row) == Some(syntax::ARRAY_LITERAL_EXPRESSION))
                .then(|| self.type_of(row))
                .flatten()
                .and_then(|ty| match ty {
                    HirType::Managed(ManagedType::Object(ty)) => Some(ty),
                    _ => None,
                })
        };
        let types: Vec<_> = rows.iter().copied().map(row_type).collect::<Option<_>>()?;
        let first = *types.first()?;
        Some((|| {
            let shape = self.layout_of(literal, first)?;
            for (row, ty) in rows.into_iter().zip(types) {
                let layout = self.layout_of(row, ty)?;
                if layout.fields.len() != shape.fields.len()
                    || layout
                        .fields
                        .iter()
                        .zip(&shape.fields)
                        .any(|(a, b)| a.ty != b.ty)
                    || self
                        .children(row)
                        .iter()
                        .any(|&item| self.kind_of(item) == Some(syntax::SPREAD_ELEMENT))
                {
                    return Err(
                        self.unsupported(row, "a tuple walk with unresolved element shapes")
                    );
                }
                self.lower_expression(row)?;
            }
            let row = HirType::Managed(ManagedType::Object(first));
            let ty = HirType::Managed(ManagedType::Array(Box::new(row)));
            Ok(self.unknown_cut_value(sequence, ty))
        })())
    }

    fn lower_for_of_sequence(
        &mut self,
        initializer: NodeId,
        sequence: NodeId,
    ) -> Result<ValueId, Diagnostic> {
        if self.probing_cut_writes()
            && self
                .for_of_pattern(initializer, syntax::ARRAY_BINDING_PATTERN)
                .is_some()
            && let Some(value) = self.probe_tuple_walk(sequence)
        {
            return value;
        }
        let value = self.lower_iterated(sequence)?;
        super::assertions::present_payload(self, sequence, value)
    }

    /// The keys a `for...in` walks, listed before its body runs. An array's
    /// are not: the body may remove an index the walk has yet to reach.
    fn enumerated_keys(&mut self, id: NodeId, object: NodeId) -> Result<ValueId, Diagnostic> {
        let refused = "a `for...in` over something without named fields";
        if matches!(
            self.type_of(object),
            Some(HirType::Managed(
                ManagedType::Array(_) | ManagedType::View(_)
            ))
        ) {
            return Err(self.unsupported(id, refused));
        }
        self.decide_object_keys(id, object).map_err(|why| {
            let named = matches!(
                self.type_of(object),
                Some(HirType::Managed(ManagedType::Object(_)))
            );
            if named {
                why
            } else {
                self.unsupported(id, refused)
            }
        })
    }

    /// The type of the pair a head taking one value is given, where the walk is
    /// one of pairs: it hands over two values, and the pair is built where it
    /// is bound.
    fn pair_taken_whole(
        &mut self,
        id: NodeId,
        head: &Head,
        (sequence, value): (NodeId, ValueId),
        forced: Option<&'static str>,
    ) -> Result<Option<HirType>, Diagnostic> {
        if Self::pair_walk(&self.values[value.0 as usize].ty, forced).is_none() {
            return Ok(None);
        }
        if self.claims_its_elements(sequence, value) {
            return Err(self.unsupported(
                id,
                "a `for...of` over the `[index, element]` pairs of an array a type predicate \
                 claims to know the elements of",
            ));
        }
        self.pair_type_of(id, head).map(Some)
    }

    /// Whether `sequence` names something declared `unknown` that the checker was
    /// told is an array of something narrower: `Array.isArray` says nothing of what the
    /// elements are, and nothing else tested one.
    fn claims_its_elements(&self, sequence: NodeId, value: ValueId) -> bool {
        let HirType::Managed(ManagedType::Array(element)) = &self.values[value.0 as usize].ty
        else {
            return false;
        };
        let mut named = self.through_parentheses(sequence);
        if self.kind_of(named) == Some(syntax::PROPERTY_ACCESS_EXPRESSION)
            && let Some(&member) = self.children(named).last()
        {
            named = member;
        }
        let declared = self
            .node(named)
            .symbol
            .and_then(|symbol| self.snapshot.symbols.get(symbol.0 as usize))
            .map_or(&[][..], |symbol| &symbol.declarations);
        **element != HirType::Erased
            && declared.iter().any(|declaration| {
                self.snapshot
                    .node_types
                    .get(declaration)
                    .and_then(|ty| self.snapshot.types.get(ty.0 as usize))
                    .is_some_and(|record| {
                        matches!(
                            record.kind,
                            TypeKind::Any | TypeKind::Unknown | TypeKind::NonPrimitive
                        )
                    })
            })
    }

    /// The symbol of each name a head binds in order, a hole's `None`.
    pub(super) fn in_order_symbols(&self, head: &Head) -> Result<Vec<Option<u32>>, Diagnostic> {
        let Head::InOrder(names) = head else {
            return Ok(Vec::new());
        };
        names
            .iter()
            .map(|name| {
                let Some(name) = *name else {
                    return Ok(None);
                };
                let symbol = self
                    .node(name)
                    .symbol
                    .ok_or_else(|| self.unsupported(name, "a `for...of` name with no symbol"))?;
                Ok(Some(symbol.0))
            })
            .collect()
    }

    /// The names the patterns of a head declare.
    fn declared_by_the_head(&self, head: &Head, declared: &mut Vec<u32>) {
        match head {
            Head::Pattern(pattern) => self.pattern_symbols(*pattern, declared),
            Head::Halves(halves) => {
                for half in halves.iter().flatten() {
                    match self.node(*half).symbol {
                        Some(symbol) if self.kind_of(*half) == Some(syntax::IDENTIFIER) => {
                            declared.push(symbol.0);
                        }
                        _ => self.pattern_symbols(*half, declared),
                    }
                }
            }
            Head::InOrder(_) | Head::Assign(_) => {}
        }
    }

    /// State carried between steps, excluding bindings declared within the walk.
    pub(super) fn carried_by_walk(
        &self,
        id: NodeId,
        body: NodeId,
        head: &Head,
        element_symbols: &[Option<u32>],
        index: Option<u32>,
    ) -> Vec<u32> {
        let mut carried: Vec<u32> = index.into_iter().collect();
        self.assigned_symbols(body, &mut carried);
        self.carry_what_the_head_assigns(head, &mut carried);
        if let Some(symbol) = self.for_each_catch_binding(id)
            && !carried.contains(&symbol)
        {
            carried.push(symbol);
        }
        let mut declared: Vec<u32> = element_symbols.iter().flatten().copied().collect();
        self.declared_by_the_head(head, &mut declared);
        self.declared_symbols(body, &mut declared);
        carried.retain(|symbol| Some(*symbol) == index || !declared.contains(symbol));
        self.note_walk_var_writes(id, &mut carried);
        carried
    }

    /// The body of a walk, and what leaving it early closes.
    fn lower_walked_body(
        &mut self,
        id: NodeId,
        walk: &Walk,
        from_sync: Option<FromSync>,
        depth: usize,
        regions: [NodeId; 2],
        each: impl FnOnce(&mut Self) -> Result<(), Diagnostic>,
    ) -> Result<(), Diagnostic> {
        if let Some(from) = from_sync {
            self.lower_closing_body(id, Exit::FromSync(from), depth, each)
        } else if let Walk::Protocol { iterator, .. } = walk {
            self.lower_iterator_body(id, *iterator, depth, &regions, each)
        } else if let Some(close) = Self::async_close_of(walk, id) {
            self.lower_async_walk_body(close, depth, each)
        } else if let Some(close) = Self::generator_close_of(walk, id) {
            self.lower_generator_body(close, depth, each)
        } else {
            each(self)
        }
    }

    pub(super) fn lower_for_of(&mut self, id: NodeId, over: Over) -> Result<(), Diagnostic> {
        // `for await` carries the keyword as a **fourth child**, so the shape
        // here is four rather than three.
        //
        // The keyword does not choose the step -- the sequence's type does,
        // because an `async function*` is what makes a walk asynchronous. What
        // it chooses is whether a *synchronous* sequence is awaited
        // ([`super::for_await`]).
        let Some((awaiting, [initializer, sequence, body])) = for_each_parts(self, id) else {
            return Err(self.unsupported(id, "a `for...of` of unexpected shape"));
        };
        if awaiting {
            self.carry_the_throws_of(&[id]);
        }

        // What the head binds: one name, the two of `[key, value]`, or a
        // pattern taken apart from the single value the walk produces. Refined
        // below, once the sequence is in hand.
        let head = self.for_of_head(initializer)?;

        // `for (const k of m.keys())` reads the table directly. Lowering the
        // call would build an iterator object, step it once per element and
        // throw it away, to arrive at this same walk with an indirection in
        // it -- so the method is recognized here and never lowered.
        // **`for...in` is this loop over the keys**, which is what it means for
        // a compiled object: the layout's field names in the order the program
        // wrote them, which is the same list `Object.keys` answers and the same
        // order the specification asks for. A class's methods live on the
        // descriptor rather than as own properties, so there is no prototype
        // chain to walk and nothing enumerable to inherit -- the two questions
        // that make `for...in` differ from `Object.keys` in JavaScript both have
        // the answer "none" here.
        //
        // Built as the *same* walk rather than a second one, because a second
        // would be a counted loop over an array written twice.
        let (sequence, forced) = match over {
            Over::Elements => self.sequence_source(sequence),
            Over::Keys => (sequence, None),
        };
        let direct = if awaiting || forced.is_some() {
            None
        } else {
            match self.lower_own_key_walk(id, [initializer, sequence, body], over, &head)? {
                super::own_key_walks::WalkSource::Lowered => return Ok(()),
                super::own_key_walks::WalkSource::Array(array) => Some(array),
                super::own_key_walks::WalkSource::Ordinary => None,
            }
        };
        let sequence_value = if let Some(array) = direct {
            array
        } else {
            match over {
                Over::Elements => self.lower_for_of_sequence(initializer, sequence)?,
                // Named for the loop the source wrote rather than for the helper
                // this shares. `decide_object_keys` refuses an array as "an
                // `Object` static over something that is not an object", which is a
                // true sentence about a call the program did not make.
                //
                // An array is the case it refuses, and `for...in` over one is a
                // real thing: node answers its indices **as strings**, `"0"` and
                // `"1"`. That is a different list from the layout's field names and
                // is not built here, so it is refused rather than answered with the
                // wrong list.
                Over::Keys => self.enumerated_keys(id, sequence)?,
            }
        };
        self.lower_sequence_walk(
            id,
            [initializer, sequence, body],
            (sequence_value, forced),
            head,
            awaiting,
        )
    }

    fn lower_sequence_walk(
        &mut self,
        id: NodeId,
        [initializer, sequence, body]: [NodeId; 3],
        (sequence_value, forced): (ValueId, Option<&'static str>),
        head: Head,
        awaiting: bool,
    ) -> Result<(), Diagnostic> {
        let head = self.head_for_the_sequence(head, initializer, sequence_value, forced);
        let element_symbols = self.in_order_symbols(&head)?;
        // A pattern reads one value and takes it apart; the names in it are not
        // what the walk hands over.
        let wanted = match &head {
            Head::InOrder(names) => names.len(),
            Head::Halves(_) => 2,
            Head::Pattern(_) | Head::Assign(_) => 1,
        };
        let pair = if wanted == 1 {
            self.pair_taken_whole(id, &head, (sequence, sequence_value), forced)?
        } else {
            None
        };
        let wanted = if pair.is_some() { 2 } else { wanted };
        let walk = self.walk_of(sequence, sequence_value, forced, wanted)?;
        let walk = self.element_as_declared(walk, &head);
        let from_sync = if awaiting {
            self.walk_from_sync(id, &walk)?
        } else {
            None
        };

        let origin = self.origin(id);
        // The cursor. A double, like the counter a hand-written `for` produces,
        // so that specialization decides its machine type by the same rule
        // rather than by which loop it came from.
        //
        // For an array and for text it is a position and starts at zero. For a
        // table it is an entry index, and the entries are not contiguous, so
        // the first live one is asked for rather than assumed.
        let (sequence_value, index, lent) = self.walk_start(&walk, sequence_value, &origin)?;

        let carried = self.carried_by_walk(id, body, &head, &element_symbols, index);

        // `steps: true` where there is a cursor, so the loop has a latch of its
        // own: the cursor is advanced there rather than at the end of the body,
        // because `continue` jumps to the latch and would otherwise skip the
        // advance and hang.
        //
        // The protocol takes `false`, which makes the *header* the latch -- and
        // that is not a saving but the requirement. `next()` is called in the
        // header, so `continue` has to arrive there; a protocol loop with a
        // latch of its own would step the iterator nowhere and spin.
        let steps = !matches!(walk, Walk::Protocol { .. } | Walk::Generator { .. });
        let record = self.begin_loop(id, &carried, steps, &origin)?;

        // The test, built rather than lowered: the source has no node for it.
        // A position runs while it is inside the length; an entry index runs
        // until the table says there is no next live entry.
        // For the protocol `at` is the `done` the step answered, and `stepped`
        // is the result it came out of -- read again in the body, which the
        // header dominates. One call answers "again?" here and "with what?"
        // there; calling `next()` for each would drop every other element.
        let (stepped, at) = if let Some(index) = index {
            (None, self.bindings[&index])
        } else {
            let (step, done) = match &from_sync {
                Some(from) => self.step_from_sync(from, &walk, &origin)?,
                None => self.protocol_step(id, &walk, &origin)?,
            };
            (Some(step), done)
        };
        let cond = self.walk_condition(&walk, at, sequence_value, &origin)?;
        if let Some(from) = &from_sync {
            let completion = stepped.zip(walk.answer());
            self.test_from_sync(from, cond, completion, &record, &origin)?;
        } else {
            self.test_loop(cond, &record);
        }
        self.switch_to(record.body);

        let values = if wanted == 1 {
            let turn = (sequence_value, at, stepped);
            let bound = head.bound().and_then(|name| self.type_of(name));
            let bound = bound.as_ref();
            vec![match &from_sync {
                Some(from) => {
                    self.awaited_element_into(from, (&walk, sequence), turn, bound, &origin)?
                }
                None => self.walk_element_into(&walk, Some(sequence), turn, bound, &origin)?,
            }]
        } else {
            let read = self.read_element(&walk, sequence_value, at, &origin)?;
            let values = match (&pair, <[ValueId; 2]>::try_from(read)) {
                (Some(pair), Ok(halves)) => vec![self.pair_of(id, pair, halves, Some(sequence))?],
                (_, read) => read.map_or_else(|one| one, Vec::from),
            };
            match &from_sync {
                Some(from) => self.await_from_sync(from, &head, values, &origin)?,
                None => values,
            }
        };
        let each = |this: &mut Self| {
            this.bind_head(id, &head, &element_symbols, values)?;
            this.lower_statement(body)
        };
        self.lower_walked_body(
            id,
            &walk,
            from_sync,
            record.depth,
            [initializer, body],
            each,
        )?;
        let step = match index {
            // Nothing between iterations: the header is the latch, and the
            // header is where `next()` is called.
            None => Step::None,
            Some(cursor) => Step::Walk {
                cursor,
                walk,
                sequence: sequence_value,
            },
        };
        self.end_loop(&record, step)?;
        self.unlend_walked(lent, &origin);
        Ok(())
    }
}
