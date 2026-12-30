//! Resolve and bind JavaScript receivers.

use super::{
    Absent, ClassTest, Diagnostic, FuncBuilder, HeritageKind, HirType, ManagedType, NodeId, OpKind,
    PropertyKey, Terminator, TypeId, TypeKind, ValueId, describe, instance_type_of, syntax,
    the_constructor_declared_by,
};

/// Whether a declaration of this kind binds its own `this`, so a `this` inside it
/// is not about the scope around it.
///
/// `ARROW_FUNCTION` is deliberately absent: an arrow inherits. One list for the
/// walks that ask -- down a subtree for the first use of the receiver that
/// belongs to it (`first_receiver_use`, `mentions_this`) and up from a `this`
/// to the declaration whose binding it reads (`this_is_never_bound`) -- because
/// two copies of it were already written out when the third was about to be.
pub(super) const fn binds_its_own_this(kind: u16) -> bool {
    matches!(
        kind,
        syntax::FUNCTION_EXPRESSION
            | syntax::FUNCTION_DECLARATION
            | syntax::METHOD_DECLARATION
            | syntax::CONSTRUCTOR
            | syntax::GET_ACCESSOR
            | syntax::SET_ACCESSOR
            | syntax::CLASS_DECLARATION
    )
}

/// Whether a node of this kind uses the receiver of the scope it belongs to.
///
/// `this` names it, and so does `super`: `super.m()`, `super.x` and
/// `super.x = v` run the base's member *with this receiver*. One predicate for
/// every walk that decides whether a body needs the enclosing receiver --
/// above all an arrow's capture of it. With `this` alone, an arrow writing only
/// `super.m()` captured nothing and its `super` call took the closure object
/// as the receiver: a closure frame read as the base class.
pub(super) const fn uses_the_receiver(kind: u16) -> bool {
    matches!(kind, syntax::THIS_KEYWORD | syntax::SUPER_KEYWORD)
}

/// Why a `super` in an arrow a derived constructor creates before its
/// `super()` statement is refused: the receiver the arrow captures is unbound
/// until `super()` returns, and whether the arrow runs before then is a
/// question about run order no syntax answers. Capturing it anyway would read
/// the unbound receiver where node throws a `ReferenceError`, the gap
/// `tests/outcomes/an-arrow-reading-this-before-super-does-not-throw` records
/// for `this`.
pub(super) const SUPER_IN_AN_ARROW_BEFORE_SUPER_CALL: &str =
    "`super` in an arrow a derived constructor creates before its `super()` statement";

/// What a `this` that a derived constructor reads before its `super()` throws.
///
/// The words are V8's, which is what node prints and what a program comparing
/// messages would see; the class is the specification's.
const UNBOUND_THIS: &str = "Must call super constructor in derived class before accessing 'this' or returning from derived constructor";

/// Why a generic `function` declaration that reads its own `this` is refused
/// as a value: its copies are reached through the canonical generic value,
/// whose kernels name the written entry, which passes `undefined`.
pub(super) const A_GENERIC_DECLARATION_READING_THIS: &str =
    "a generic `function` declaration that reads its own `this`, used as a value";

impl FuncBuilder<'_> {
    /// The program class's instance type, as the checker has `this` in the
    /// constructor being lowered.
    pub(super) fn this_instance_type(&self, id: NodeId) -> Result<TypeId, Diagnostic> {
        let mut node = self.node(id).parent;
        while let Some(at) = node {
            if matches!(
                self.kind_of(at),
                Some(syntax::CLASS_DECLARATION | syntax::CLASS_EXPRESSION)
            ) {
                return instance_type_of(self.snapshot, at)
                    .ok_or_else(|| self.unsupported(id, "a class with no instance type"));
            }
            node = self.node(at).parent;
        }
        Err(self.unsupported(id, "`super(...)` outside a class"))
    }

    pub(super) fn is_nullable_method_this(&self, node: NodeId) -> bool {
        if self.this_absence != Absent::Undefined {
            return false;
        }
        let node = self.through_assertions(node);
        self.kind_of(node) == Some(syntax::THIS_KEYWORD)
            || self.this.is_some_and(|receiver| {
                self.node(node)
                    .symbol
                    .and_then(|symbol| self.bindings.get(&symbol.0))
                    .is_some_and(|&bound| bound == receiver)
            })
    }

    pub(super) fn is_nullable_method_receiver(&self, value: ValueId) -> bool {
        self.this_absence == Absent::Undefined && self.this == Some(value)
    }

    pub(super) fn require_method_object(
        &mut self,
        at: NodeId,
        value: ValueId,
    ) -> Result<(), Diagnostic> {
        if let Some(absent) = self.absence_of(at, value) {
            self.refuse_when(
                at,
                absent,
                "TypeError",
                "Cannot convert undefined or null to object",
            )?;
        }
        Ok(())
    }

    /// An arrow inherits the method-value entry's optional receiver when
    /// its lexical method can be called through a callable.
    pub(super) fn captures_nullable_method_this(&self, arrow: NodeId) -> bool {
        let mut at = self.syntactic_parent(arrow);
        while let Some(node) = at {
            let Some(kind) = self.kind_of(node) else {
                return false;
            };
            if binds_its_own_this(kind) || super::declares_a_class(kind) {
                return kind == syntax::METHOD_DECLARATION
                    && self.closures.iter().any(|info| {
                        matches!(info.source, super::ClosureSource::Method { .. })
                            && info.node == node
                            && info.reads_this
                    });
            }
            at = self.syntactic_parent(node);
        }
        false
    }

    /// `this`: the receiver -- after a check where the receiver is one the
    /// language says was never bound.
    pub(super) fn lower_this(&mut self, id: NodeId) -> Result<ValueId, Diagnostic> {
        self.request_capture(super::THIS_CAPTURE);
        let this = self
            .this
            .ok_or_else(|| self.unsupported(id, "`this` outside a method"))?;
        if self.this_is_never_bound(id) {
            self.throw_unbound_this(id)?;
        }
        Ok(this)
    }

    /// Why a use of the receiver at `at` has no instance receiver to read,
    /// worded by the keyword the program wrote there: a `this` outside any
    /// method, or a `super` in a static member, whose receiver is the class.
    pub(super) fn no_receiver_for(&self, at: NodeId) -> Diagnostic {
        if self.kind_of(at) == Some(syntax::SUPER_KEYWORD) {
            self.unsupported(at, "`super` in a static member")
        } else {
            self.unsupported(at, "`this` outside a method")
        }
    }

    /// The receiver a `super` member access runs the base's member with: the
    /// bound `this` of the scope the `super` belongs to.
    ///
    /// In an arrow that is the captured `this` (`uses_the_receiver` makes every
    /// capture walk take it for a `super`), never the closure's own parameter,
    /// which is what `self.this` holds in a closure body before its captures are
    /// bound. A receiver of a closure type would be that parameter, so it is
    /// refused by name rather than read as the base class. `None` where there
    /// is no instance receiver at all -- a static member -- for the caller's
    /// static route.
    pub(super) fn super_receiver(&mut self, id: NodeId) -> Option<Result<ValueId, Diagnostic>> {
        self.request_capture(super::THIS_CAPTURE);
        let this = self.this?;
        if self
            .class_environment
            .iter()
            .any(|&(_, record)| this == record)
        {
            return None;
        }
        Some((|| {
            if self.super_in_an_arrow_before_super_call(id) {
                return Err(self.unsupported(id, SUPER_IN_AN_ARROW_BEFORE_SUPER_CALL));
            }
            if let HirType::Managed(ManagedType::Object(ty)) = self.values[this.0 as usize].ty
                && crate::hir::is_closure_type(ty)
            {
                return Err(
                    self.unsupported(id, "a `super` whose receiver its closure did not capture")
                );
            }
            if self.this_is_never_bound(id) {
                self.throw_unbound_this(id)?;
            }
            Ok(this)
        })())
    }

    /// Whether `id` is a `super` inside an arrow that a constructor creates
    /// before a `super(...)` statement of its own body has run.
    ///
    /// Read off the syntax, conservatively: the arrow (the outermost, where
    /// arrows nest) must sit in a statement of the constructor's body that comes
    /// after a statement which is exactly `super(...)`. A `super()` in a branch,
    /// a loop or a `try` does not count, and neither does one whose arguments
    /// hold the arrow, since they run before it returns.
    pub(super) fn super_in_an_arrow_before_super_call(&self, id: NodeId) -> bool {
        let mut arrow = None;
        let mut home = None;
        let mut at = self.node(id).parent;
        while let Some(node) = at {
            match self.kind_of(node) {
                Some(syntax::ARROW_FUNCTION) => arrow = Some(node),
                Some(kind)
                    if binds_its_own_this(kind)
                        || matches!(
                            kind,
                            syntax::PROPERTY_DECLARATION | syntax::CLASS_STATIC_BLOCK
                        ) =>
                {
                    home = Some(node);
                    break;
                }
                _ => {}
            }
            at = self.node(node).parent;
        }
        let (Some(arrow), Some(constructor)) = (arrow, home) else {
            return false;
        };
        if self.kind_of(constructor) != Some(syntax::CONSTRUCTOR) {
            return false;
        }
        let Some(body) = self
            .children(constructor)
            .into_iter()
            .find(|child| self.kind_of(*child) == Some(syntax::BLOCK))
        else {
            return true;
        };
        for statement in self.children(body) {
            if statement == arrow || self.is_within(arrow, statement) {
                return true;
            }
            if self.is_super_call_statement(statement) {
                return false;
            }
        }
        true
    }

    /// Whether `this` at `id` -- or a constructor ending at `id` -- belongs to a
    /// binding no `super()` initialises: see [`Self::never_binds_this`] for
    /// which constructors those are.
    ///
    /// A derived constructor's `this` is uninitialised until `super()` returns,
    /// so where nothing calls it the binding never is: every read of `this`, and
    /// leaving the constructor without returning an object -- falling off its
    /// end, or a bare `return` -- is a `ReferenceError`. This compiler allocates
    /// the instance before the constructor runs, so `this` was simply the object,
    /// and four recorded test262 cases answered "nothing was thrown" or the next
    /// `throw`.
    ///
    /// **Read off the syntax**, because it is a fact about where the `this` is
    /// written and not about any value: up from `id`, through arrows (which
    /// inherit), to the first declaration that binds its own `this` -- or a field
    /// initialiser or static block, whose `this` is the instance or the class.
    /// TypeScript's own check (TS17009) rejects a `this` written before `super()`
    /// in an ordinary derived constructor; it does not reject one in an
    /// `extends null` constructor, which has no `super()` to have called.
    ///
    /// **Not covered, and recorded:** an arrow that reads `this` called before
    /// `super()` in a constructor whose base is a class. That is a question
    /// about the order things run in, which no syntax can answer.
    pub(super) fn this_is_never_bound(&self, id: NodeId) -> bool {
        let owner =
            std::iter::successors(self.node(id).parent, |at| self.node(*at).parent).find(|at| {
                self.kind_of(*at).is_some_and(|kind| {
                    binds_its_own_this(kind)
                        || matches!(
                            kind,
                            syntax::PROPERTY_DECLARATION | syntax::CLASS_STATIC_BLOCK
                        )
                })
            });
        let Some(constructor) = owner.filter(|at| self.kind_of(*at) == Some(syntax::CONSTRUCTOR))
        else {
            return false;
        };
        // A member is in a list, so its class is a parent or two up.
        std::iter::successors(self.node(constructor).parent, |at| self.node(*at).parent)
            .take(3)
            .find(|at| {
                matches!(
                    self.kind_of(*at),
                    Some(syntax::CLASS_DECLARATION | syntax::CLASS_EXPRESSION)
                )
            })
            .is_some_and(|class| self.never_binds_this(class))
    }

    /// Whether `at` -- a `return` -- leaves the constructor of a class with an
    /// `extends` clause. A `return` inside an arrow or any other function
    /// leaves that function instead.
    pub(super) fn returns_from_a_derived_constructor(&self, at: NodeId) -> bool {
        let owner =
            std::iter::successors(self.node(at).parent, |up| self.node(*up).parent).find(|up| {
                self.kind_of(*up).is_some_and(|kind| {
                    kind == syntax::ARROW_FUNCTION
                        || binds_its_own_this(kind)
                        || matches!(
                            kind,
                            syntax::PROPERTY_DECLARATION | syntax::CLASS_STATIC_BLOCK
                        )
                })
            });
        let Some(constructor) = owner.filter(|up| self.kind_of(*up) == Some(syntax::CONSTRUCTOR))
        else {
            return false;
        };
        std::iter::successors(self.node(constructor).parent, |up| self.node(*up).parent)
            .take(3)
            .find(|up| {
                matches!(
                    self.kind_of(*up),
                    Some(syntax::CLASS_DECLARATION | syntax::CLASS_EXPRESSION)
                )
            })
            .is_some_and(|class| {
                self.children(class)
                    .into_iter()
                    .filter(|child| self.kind_of(*child) == Some(syntax::HERITAGE_CLAUSE))
                    .any(|clause| {
                        HeritageKind::from_data(self.node(clause).data) == HeritageKind::Extends
                    })
            })
    }

    /// Whether the constructor `class` declares can never bind its `this`: the
    /// class `extends null`, whose `super()` itself throws (`null` is not a
    /// constructor) -- or it extends a class and its constructor calls `super()`
    /// nowhere, arrows included, which a `.js` file may write (TypeScript's
    /// TS2377 refuses it in a `.ts` one). `false` for a class with no `extends`,
    /// whose `this` is bound on entry, and for one with no constructor written,
    /// whose default constructor calls `super(...args)`.
    ///
    /// Only *whether* a call is written: a `super()` behind an `if` not taken
    /// leaves `this` unbound too, and that is a question about what runs.
    pub(super) fn never_binds_this(&self, class: NodeId) -> bool {
        if self.extends_null(class) {
            return true;
        }
        let derived = self
            .children(class)
            .into_iter()
            .filter(|child| self.kind_of(*child) == Some(syntax::HERITAGE_CLAUSE))
            .any(|clause| HeritageKind::from_data(self.node(clause).data) == HeritageKind::Extends);
        // **A constructor with a body.** One with none is a signature -- a native
        // class's in a `.d.ts` (`class NSString extends NSObject { constructor(…) }`),
        // or an ambient one -- and says nothing about `super()`. Read as "calls it
        // nowhere", every construction of a bound Objective-C subclass counted as
        // throwing, and `interop/macos-notes`' `new NSString(…)` inside a `try` was
        // refused.
        let Some(constructor) = the_constructor_declared_by(self, class)
            .filter(|_| derived)
            .filter(|constructor| {
                self.children(*constructor)
                    .into_iter()
                    .any(|child| self.kind_of(child) == Some(syntax::BLOCK))
            })
        else {
            return false;
        };
        let mut subtree = Vec::new();
        self.subtree(constructor, &mut subtree);
        !subtree.iter().any(|node| {
            self.call_site(*node)
                .is_some_and(|site| self.kind_of(site.callee) == Some(syntax::SUPER_KEYWORD))
        })
    }

    /// Whether a class's heritage is the literal `null` -- `extends null`, the one
    /// heritage that is not a class. Only the target itself: `extends Base<null>`
    /// names `null` as a type argument, deeper in the clause.
    fn extends_null(&self, class: NodeId) -> bool {
        self.children(class)
            .into_iter()
            .filter(|child| self.kind_of(*child) == Some(syntax::HERITAGE_CLAUSE))
            .flat_map(|clause| self.children(clause))
            .any(|target| {
                let expression = if self.kind_of(target) == Some(syntax::NULL_KEYWORD) {
                    Some(target)
                } else {
                    self.children(target).first().copied()
                };
                expression.is_some_and(|expression| {
                    self.kind_of(expression) == Some(syntax::NULL_KEYWORD)
                })
            })
    }

    /// Throw [`UNBOUND_THIS`]'s `ReferenceError` from here, leaving the builder in
    /// a block nothing reaches -- so the expression that asked still has its value,
    /// and `fold::decided_branches` removes the dead edge before anything reads it.
    pub(super) fn throw_unbound_this(&mut self, id: NodeId) -> Result<(), Diagnostic> {
        let origin = self.origin(id);
        let always = self.push(OpKind::ConstBool(true), HirType::Bool, origin);
        self.refuse_when(id, always, "ReferenceError", UNBOUND_THIS)
    }

    /// Whether a literal's member named `name` is **storage** on its type:
    /// a field the type declares -- `write?: Callback` -- or a method the
    /// type's literals made one (`Hierarchy::stored`). Either way the layout
    /// has the slot, a method written for it is the closure that goes in, and
    /// there is no `T#write` to emit. Asked by the literal that fills the slot
    /// and by the walk that emits member functions, so the two agree.
    pub(super) fn literal_member_is_storage(&self, ty: TypeId, name: &PropertyKey) -> bool {
        super::member_layouts::literal_member_is_storage(self.snapshot, self.hierarchy, ty, name)
    }

    /// Whether `id` sits inside `ancestor`'s subtree.
    pub(super) fn is_within(&self, id: NodeId, ancestor: NodeId) -> bool {
        let mut at = self.node(id).parent;
        while let Some(node) = at {
            if node == ancestor {
                return true;
            }
            at = self.node(node).parent;
        }
        false
    }

    /// Whether a `METHOD_DECLARATION` is a member of an object literal that a
    /// closure could stand in for.
    ///
    /// A class's method is never one -- it has a receiver and a slot -- and a
    /// generator method keeps its frame, which a closure has no room for, so
    /// it is left on the path that already refuses it by name.
    pub(super) fn is_a_literal_method(&self, id: NodeId) -> bool {
        self.syntactic_parent(id)
            .is_some_and(|parent| self.kind_of(parent) == Some(syntax::OBJECT_LITERAL_EXPRESSION))
            && !self
                .node(id)
                .modifiers
                .contains(nts_semantic_schema::DeclarationModifiers::GENERATOR)
    }

    /// Whether a `function` declaration lowered as a function of this program
    /// reads its own `this`, and so takes the call's: its body is lowered under
    /// [`receiving_function_name`](super::receiving_function_name) and its name passes `undefined`. A nested
    /// one that captures is a closure instead, and takes it as a `function`
    /// expression does (`ClosureInfo::reads_this`).
    pub(super) fn declaration_reads_this(&self, id: NodeId) -> bool {
        self.kind_of(id) == Some(syntax::FUNCTION_DECLARATION) && self.binds_this(id)
    }

    /// Whether a function expression's own `this` is reachable from its body.
    pub(super) fn binds_this(&self, id: NodeId) -> bool {
        // **The body decides, and a `this` parameter on its own does not.**
        //
        // `function (this: T, ...)` declares nothing at run time: TypeScript's
        // `this` parameter is a type annotation about the *caller's* receiver,
        // erased before any backend sees it -- `lower_param` already answers
        // `Ok(Vec::new())` for it. So a body that never mentions `this` cannot
        // observe which receiver it was called with, and is a closure like any
        // other.
        //
        // This used to return `true` on the parameter alone, and what it cost
        // was one construct behind sixty-four cascades. `events`'
        // `onceRecord` writes
        //
        //     const wrapper: Listener = function (this: unknown, ...args) {
        //         ... target.removeListener(type, wrapper) ...
        //     };
        //
        // whose `this` is annotated and never read, so `EventEmitter#once` and
        // `#prependOnceListener` were refused, and with them `Readable#once`,
        // `Socket#_read`, `Socket#_final` and four `Utf8Stream` methods across
        // ten modules. The refusal also said `uses its own `this`` about a body
        // that does not.
        //
        // **What the old test was protecting is kept, and it is the real
        // hazard:** a wrapper that forwards the caller's receiver -- `util`'s
        // `promisified` and `callbackified` are the live ones -- becomes silently
        // wrong as an arrow, which rebinds `this` to module scope. Such a body
        // takes the call's `this` now (`ClosureInfo::reads_this`). Both read `this` in their bodies (`this,`
        // into `Reflect.apply`, and `maybeCb.bind(this)`), so the body walk
        // still catches them. Checked against those two rather than argued
        // from the example in the doc.
        let mut found = false;
        for child in &self.node(id).children {
            self.mentions_this(*child, &mut found);
        }
        found
    }

    /// The first use of the receiver (`this` or `super`) in a subtree that
    /// belongs to the enclosing scope.
    ///
    /// [`Self::mentions_this`] answers whether there is one; this returns it,
    /// because a capture needs a node to take its *type* from
    /// ([`Self::receiver_type_at`]) and the arrow's own node has the arrow's
    /// type. Same walk, same rule about what rebinds.
    pub(super) fn first_receiver_use(&self, id: NodeId) -> Option<NodeId> {
        match self.kind_of(id) {
            Some(kind) if uses_the_receiver(kind) => return Some(id),
            Some(kind) if binds_its_own_this(kind) => return None,
            _ => {}
        }
        self.node(id)
            .children
            .iter()
            .find_map(|child| self.first_receiver_use(*child))
    }

    /// The type of the receiver a use of it at `at` reads: a `this` node's own
    /// type, and for `super` -- whose node the checker types as the base -- the
    /// instance type of the class that wrote it, which is what a `this` beside
    /// it would be. `None` for a `super` in a static member or outside a class.
    pub(super) fn receiver_type_at(&self, at: NodeId) -> Option<HirType> {
        if self.kind_of(at) != Some(syntax::SUPER_KEYWORD) {
            return self.type_of(at);
        }
        self.represent(self.receiver_declared_type(at)?)
    }

    /// The checker's type for the receiver a use of it at `at` reads, before
    /// representation: see [`Self::receiver_type_at`].
    pub(super) fn receiver_declared_type(&self, at: NodeId) -> Option<TypeId> {
        if self.kind_of(at) != Some(syntax::SUPER_KEYWORD) {
            return self.snapshot.node_types.get(&at).copied();
        }
        instance_type_of(self.snapshot, self.lexical_home_class(at)?)
    }

    /// The receiver in a subtree, not counting one that rebinds it.
    fn mentions_this(&self, id: NodeId, found: &mut bool) {
        if *found {
            return;
        }
        match self.kind_of(id) {
            Some(kind) if uses_the_receiver(kind) => {
                *found = true;
                return;
            }
            // Binds its own `this`, so anything inside is not about ours.
            Some(kind) if binds_its_own_this(kind) => return,
            _ => {}
        }
        for child in &self.node(id).children {
            self.mentions_this(*child, found);
        }
    }

    /// Whether an object type declares no member at all.
    ///
    /// `{}` is the one that matters: the checker narrows `unknown` to it after
    /// `!== null`, and it names no shape.
    pub(super) fn declares_nothing(&self, ty: TypeId) -> bool {
        matches!(
            self.snapshot.types.get(ty.0 as usize).map(|record| &record.kind),
            Some(TypeKind::Object { properties }) if properties.is_empty()
        )
    }

    /// The value a parameter was lowered to, by its index.
    ///
    /// `lower_param` binds by symbol, which is what a body wants and what a
    /// forwarding wrapper cannot use -- it has no body and no mention of the
    /// name. An index is unique within a function, so this is unambiguous.
    /// The `this` a `function` expression's body reads, from the erased value
    /// the call passed (`ClosureInfo::reads_this`), at the type the body was
    /// checked against: the checker's type for a `this` in it, which is the
    /// declared `this:` parameter, or `any` where there is none.
    ///
    /// **Proven, never trusted.** An `Unerase` is unchecked, and a `this:`
    /// annotation is not checked at a call through a cast: React calls
    /// `(callback as (this: unknown) => unknown).call(context)`. So:
    /// - `unknown` or `any`: the erased value itself, which the body reads as
    ///   it reads any erased value;
    /// - an object type -- a class, an interface, an object literal's type -- an
    ///   `instanceof` test against its layout and the classes under it, and the
    ///   body reads it at that layout, as it reads every object. Where the test
    ///   fails the program **stops, by name**, rather than throwing a
    ///   `TypeError` JavaScript would not: TypeScript's object types are
    ///   structural, so `bump.call({ count: 0 }, 1)` type-checks and runs in
    ///   node, and this compiler cannot read an object at a layout it is not.
    ///   Where the body's first effect is a private-name access on `this`
    ///   that the failed test decides, it throws that access's `TypeError`
    ///   instead (`FuncBuilder::brand_failure_on_entry`);
    /// - anything else (a union, a primitive) has no such test, and is refused
    ///   by name.
    ///
    /// A generator's `this` is one of its parameters, so its frame keeps it
    /// with them, and the test is in the body, which runs at the first `next()`
    /// -- where node would first read it.
    pub(super) fn receive_this(
        &mut self,
        id: NodeId,
        this: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let read = self
            .node(id)
            .children
            .iter()
            .find_map(|child| self.first_receiver_use(*child));
        let Some(declared) = read.and_then(|node| self.receiver_declared_type(node)) else {
            return Ok(this);
        };
        let ty = self.represent(declared);
        let class = match ty {
            Some(HirType::Erased) => return Ok(this),
            Some(HirType::Managed(ManagedType::Object(class)))
                if self.layout_of(id, class).is_ok() =>
            {
                class
            }
            _ => {
                return Err(self.unsupported(
                    id,
                    &format!(
                        "a `function` whose `this` is declared as {}, which has no test this \
                         compiler can make at the call",
                        describe(self.snapshot, declared)
                    ),
                ));
            }
        };
        // A brand check reads this `this` only where the plan foresaw it
        // arriving from another object (`brand_checks`).
        if !self.brands.foresees(self, class) {
            return Err(self.unsupported(
                id,
                &format!(
                    "a `function` whose `this` is {}, reached where no private brand check \
                     was planned",
                    describe(self.snapshot, declared)
                ),
            ));
        }
        let origin = self.origin(id);
        let classes = self.classes_under(class);
        let is = self.push(
            OpKind::InstanceOf {
                value: this,
                classes,
                test: ClassTest::Layout,
            },
            HirType::Bool,
            origin.clone(),
        );
        let named = describe(self.snapshot, declared);
        let refused = self.new_block();
        let carry_on = self.new_block();
        self.terminate(Terminator::Branch {
            cond: is,
            then_target: carry_on,
            then_args: Vec::new(),
            else_target: refused,
            else_args: Vec::new(),
        });
        self.switch_to(refused);
        if let Some(message) = self.brand_failure_on_entry(id, class) {
            self.throw_provided_error(id, "TypeError", &message)?;
        } else {
            let what = self.push(
                OpKind::ConstString(
                    format!(
                        "a `function` called with a `this` that is not {named}, which its body \
                         is read at"
                    )
                    .into(),
                ),
                HirType::Managed(ManagedType::String),
                origin.clone(),
            );
            self.runtime_call("nts_refused", vec![what], HirType::Void, origin.clone());
            self.terminate(Terminator::Unreachable);
        }
        self.switch_to(carry_on);
        Ok(self.push(
            OpKind::unerase(this),
            HirType::Managed(ManagedType::Object(class)),
            origin,
        ))
    }

    pub(super) fn param_value(&self, index: u32) -> Option<ValueId> {
        self.values
            .iter()
            .position(|op| matches!(op.kind, OpKind::Param(at) if at == index))
            .map(|at| ValueId(u32::try_from(at).unwrap_or(u32::MAX)))
    }

    /// Whether this parameter name is the **`this` annotation**, which is a type
    /// and not a parameter.
    ///
    /// `deepStrictEqual(this: Assert | void, ...args)` says what `this` is when
    /// the method is called, and TypeScript erases it: the emitted JavaScript
    /// has one parameter, not two. Lowering it as an ordinary one gave every
    /// such method a *second* receiver slot --
    ///
    /// ```text
    /// func Holder#withThis(this: managed<obj#1>, this: managed<obj#1>, n: f64)
    /// ```
    ///
    /// -- while the call site passed the receiver and the real arguments, so
    /// `n` landed in the annotation's slot and the declared `n` was never
    /// written. Where a call existed `verify` stopped the build with
    /// `CallArgumentCount { expected: 3, found: 2 }` -- a whole program refused,
    /// naming neither the method nor the annotation; where none existed the
    /// function was emitted with the extra slot and nothing looked at it.
    ///
    /// `this` is reserved in parameter position, so a parameter *named* `this`
    /// is this and nothing else: the test is exact rather than a guess about a
    /// name. The receiver comes from the declaration rather than from the
    /// parameter list, which is why dropping this loses nothing the body needs
    /// -- `this instanceof Holder ? this.base : 100` still answers both ways.
    ///
    /// Asked here rather than at each caller: every one of them `extend`s the
    /// result and passes an index taken before the call, so an empty answer
    /// leaves the next real parameter numbered correctly.
    pub(super) fn annotates_this(&self, name: NodeId) -> bool {
        self.kind_of(name) == Some(syntax::IDENTIFIER)
            && self
                .node(name)
                .text
                .as_ref()
                .and_then(|text| text.as_utf8())
                == Some("this")
    }

    /// Whether an expression uses the receiver (`this` or `super`), at any depth.
    ///
    /// Bounded by the node count rather than recursive, and it does **not** descend
    /// into a nested function: an arrow's `this` is the enclosing one and is the same
    /// question, but a `function` expression or a method declares its own and the
    /// answer there is about that one instead.
    pub(super) fn reads_this(&self, root: NodeId) -> bool {
        let mut stack = vec![root];
        for _ in 0..self.snapshot.nodes.len() {
            let Some(id) = stack.pop() else { return false };
            match self.kind_of(id) {
                Some(kind) if uses_the_receiver(kind) => return true,
                // A nested `function`, method or class declares its own `this`, so
                // the answer inside one is about that one: not descended into.
                Some(
                    syntax::FUNCTION_EXPRESSION
                    | syntax::FUNCTION_DECLARATION
                    | syntax::METHOD_DECLARATION
                    | syntax::CLASS_DECLARATION
                    | syntax::CLASS_EXPRESSION,
                ) => {}
                _ => stack.extend(self.children(id)),
            }
        }
        false
    }

    /// The type a member is declared with, where the type declares one.
    ///
    /// Asked only when a member is missing from a layout, to tell "there is no
    /// such member" from "there is, and it has no representation". The two
    /// have always been different and read the same.
    pub(super) fn declared_type_of(&self, ty: TypeId, member: &PropertyKey) -> Option<TypeId> {
        let record = self.snapshot.types.get(ty.0 as usize)?;
        let TypeKind::Object { properties } = &record.kind else {
            return None;
        };
        properties
            .iter()
            .find(|property| &property.name == member)
            .map(|property| property.ty)
    }
}
