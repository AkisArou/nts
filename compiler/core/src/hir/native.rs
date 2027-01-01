//! Declaration-authored C ABI types. Brands describe a foreign boundary;
//! inside TypeScript their values retain JavaScript's primitive semantics.

use nts_semantic_schema::{
    LiteralValue, MemberKind, NodeId, NodeKind, SemanticSnapshot, TypeId, TypeKind,
};

use super::{HirType, ManagedType};

mod generated;
pub use generated::{ForeignParent, GObjectThunk, GType, PropertyOperation};

/// Types currently being expanded, shared by the native type walkers.
/// A repeated sibling is legal; only meeting a type still on this path is a cycle.
#[derive(Default)]
pub(super) struct TypePath {
    visiting: Vec<TypeId>,
    recursive: bool,
}

impl TypePath {
    pub(super) fn within<T>(
        &mut self,
        ty: TypeId,
        visit: impl FnOnce(&mut Self) -> Option<T>,
    ) -> Option<T> {
        if self.visiting.contains(&ty) {
            self.recursive = true;
            return None;
        }
        self.visiting.push(ty);
        let answer = visit(self);
        self.visiting.pop();
        answer
    }
}

/// The authored ABI, retained on the call so another declaration cannot
/// change it and every backend receives the same signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
    pub name: String,
    /// Set only by the actual lowering producer, never inferred from a name.
    pub thunk: Option<GObjectThunk>,
    pub convention: Convention,
    pub parameters: Vec<Type>,
    pub result: Type,
    /// What the callee may do with each argument beyond the call, one entry per
    /// parameter. See [`Retention`].
    pub retention: Vec<Retention>,
    /// The type of each argument past the declared ones, when the C prototype
    /// ends in `...`.
    ///
    /// Spelled as a TypeScript rest parameter, which is already the right
    /// signal and needs no tag: `open(path, flags, ...rest: Uint32[])` is
    /// `int open(const char *, int, ...)`.
    ///
    /// **A type, where C has none.** The prototype constrains nothing after the
    /// comma, and this constrains everything -- which is a narrower claim than
    /// the header makes and deliberately so. A variadic argument's type is not
    /// recoverable from the callee, so it has to come from somewhere, and the
    /// declaration is the only place that can be checked. A binding that needs
    /// two shapes of `ioctl` declares two names for it.
    pub variadic: Option<Type>,
    /// The `declare module` whose `@ntsHeader` covers this declaration, when
    /// one does.
    ///
    /// The same fact [`Record::declaring_module`] carries, for the other half
    /// of what a program holds. Compiler metadata: no backend reads it and no
    /// C changes, and what it decides is which headers a translation unit needs
    /// rather than anything about the call.
    pub declared_at: Option<NodeId>,
    /// What each C parameter is *for*, one entry per parameter.
    ///
    /// The ABI in `parameters` is C's exactly, so prototypes and the witness
    /// need nothing beyond it; this is what the call site does to produce the
    /// argument. Read by lowering, which inserts the conversions. No backend
    /// reads it: by the time a backend sees the call every argument already
    /// is what C takes.
    ///
    /// **Not one-to-one with the TypeScript parameters.** A closure slot is
    /// followed by the C parameters that carry its context -- `ClosureData`,
    /// and for a retained one `ClosureNotify` -- which the declaration never
    /// spells and the caller never passes. [`Function::c_index`] maps between
    /// the two.
    pub roles: Vec<Role>,
    /// Set when the declaration returns a TypeScript `string`: the `result`
    /// is then C's `const char *`, which the call site copies into a string.
    pub returns_string: Option<ReturnedString>,
    /// Set when an Objective-C message returns an `NSArray *` the program
    /// reads as a TypeScript array (Swift's `[T]`): the `result` is then the
    /// `NSArray`, which the call site copies into an array of its elements.
    pub returns_array: Option<Bridged>,
    /// Set when an Objective-C message returns an `NSDictionary *` the
    /// program reads as a `Map<string, V>`: the values' kind, and the call
    /// site copies the entries into a map, as Swift's `[String: V]`.
    pub returns_dictionary: Option<Bridged>,
    /// Set when an Objective-C message returns an `NSSet *` the program reads
    /// as a `Set<T>`, as Swift's `Set<T>`: the elements' kind, and the call
    /// site copies them into a set.
    pub returns_set: Option<Bridged>,
    /// Set when the declaration is an Objective-C message (`@ntsSelector`)
    /// rather than a C symbol. `name` is then the TypeScript name, which no
    /// backend links against. The call is `objc_msgSend` cast to exactly this
    /// function's type, with the receiver and the selector first.
    pub send: Option<Send>,
    /// Whether the result is a reference the caller owns (+1), where the
    /// result is a counted handle. Otherwise it is borrowed (+0), and a caller
    /// that keeps it takes a reference of its own.
    ///
    /// Read by the ownership pass, which is all it needs to know: an
    /// Objective-C binding sets it from ARC's method families (`alloc`,
    /// `new`, `copy`, `mutableCopy`, `init`), and a `GObject` one would set it
    /// from GIR's `transfer-ownership="full"`.
    pub returns_owned: bool,
    /// The C parameters whose reference the callee takes over, so the caller
    /// hands the one it holds rather than releasing it after the call. `init`
    /// consumes its receiver.
    pub consumes: Vec<usize>,
    /// What the declaring module's `@ntsFramework` names: the Apple
    /// frameworks the program links because it calls this, the way
    /// `declared_at` makes it include a header. A C function can live in one
    /// (CoreFoundation's `CFRunLoopRun`) as well as a message.
    pub frameworks: Vec<String>,
    /// What the declaration's `@ntsLibrary` names: the C libraries the
    /// program links because it calls this (`gdi32` for `BitBlt`).
    pub libraries: Vec<String>,
    /// `@ntsDefault`: the C parameter an optional TypeScript parameter lands
    /// in, and what the compiler passes there when the caller leaves it out.
    pub defaults: Vec<(usize, ParameterDefault)>,
    /// `Declared<T, D>`: the handle the program receives, `T`, where `result`
    /// is the ancestor `D` C declares. The call's value is converted to it.
    pub result_as: Option<Type>,
    /// `AsNumber<C>`: `result` is a 64-bit integer the binding hands the
    /// program as a number -- exactly, so a value past 2^53 is a
    /// `RangeError` where the call answers it (Q4: the check the binding wrote
    /// by spelling the result so).
    pub result_as_number: bool,
    /// `@ntsVtable`: a COM method, called through a slot of the receiver's
    /// function table rather than a symbol. `parameters[0]` is the receiver.
    pub vtable: Option<Vtable>,
    /// `@ntsHresult`: C returns an HRESULT (`result` is `int32_t`) and writes
    /// the declared result through a `Role::Result` parameter. A negative
    /// HRESULT is thrown, and the call's value is what was written.
    pub hresult: bool,
}

/// What an `@ntsHresult` says of the C function beyond its HRESULT.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hresult {
    /// The declared parameters, then the result slot.
    Plain,
    /// `@ntsHresult composable`: a composable class's factory, whose C
    /// function takes the outer object and the inner one it answers between
    /// the declared parameters and the result slot (`Role::Outer`,
    /// `Role::Inner`).
    Composable,
    /// `@ntsHresult out`: a method with `[out]` parameters, whose declared
    /// result is an object type literal holding them -- one field per
    /// parameter in C's order, then `returnValue` for the `[out, retval]` if
    /// there is one -- as the Windows Runtime's JavaScript projection returned
    /// them. Each field is a `Role::Result` slot of its own.
    Out,
}

/// What `@ntsDefault` gives an optional parameter: an integer for a C integer
/// or boolean, `null` for a pointer that admits it. Nothing else -- a string
/// would be a managed value the binding writes for the caller, and a float
/// has no parameter that wants one yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParameterDefault {
    Int(i64),
    Null,
}

/// `@ntsDefault flags=7 cancellable=null`, read: the one parser of the tag's
/// text, which the snapshot keeps raw so that a malformed one is refused here
/// with a reason naming it.
///
/// # Errors
///
/// A word that is not `name=value`, a value that is neither an integer nor
/// `null`, or a name given twice.
pub fn parse_defaults(text: &str) -> Result<Vec<(String, ParameterDefault)>, String> {
    let mut defaults: Vec<(String, ParameterDefault)> = Vec::new();
    for word in text.split_whitespace() {
        let Some((name, value)) = word
            .split_once('=')
            .filter(|(name, _)| is_c_identifier(name))
        else {
            return Err(format!(
                "@ntsDefault `{word}` that is not `parameter=value`, as in `@ntsDefault flags=0 cancellable=null`"
            ));
        };
        let value = match value {
            "null" => ParameterDefault::Null,
            number => number.parse().map(ParameterDefault::Int).map_err(|_| {
                format!("@ntsDefault `{word}` whose value is neither an integer nor `null`")
            })?,
        };
        if defaults.iter().any(|(given, _)| given == name) {
            return Err(format!("@ntsDefault gives `{name}` twice"));
        }
        defaults.push((name.to_owned(), value));
    }
    Ok(defaults)
}

/// A COM method: the slot of the receiver's function table it is, and the
/// name the metadata gives that slot, which the binding states beside it so a
/// wrong number is a wrong claim rather than a quiet call to the neighbour.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vtable {
    pub slot: u32,
    pub method: String,
    /// `@ntsFactory`: a static of a runtime class, whose receiver is the
    /// class's activation factory as the interface this IID names.
    pub factory: Option<Factory>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Factory {
    pub class: String,
    pub iid: String,
}

/// An Objective-C message: `[receiver selector:arguments]`.
///
/// **Always a cast, never a variadic call.** `objc_msgSend` is declared
/// variadic, and calling it that way is wrong on arm64, where variadic
/// arguments are passed on the stack and the method reads them from
/// registers. Each call site casts it to the exact function type this
/// declaration spells, which is what clang itself does for `[r sel]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Send {
    /// `initWithUTF8String:`. One colon per argument, checked when the
    /// declaration is read.
    pub selector: String,
    /// `Some("NSString")` for a class method: the receiver is the class
    /// object, looked up by name, and is not a parameter. `None` for an
    /// instance method: `parameters[0]` is the receiver (`this`).
    pub class: Option<String>,
    /// `Some("Canvas")` for `super.draw(r)` in a method of `Canvas`, a class
    /// the program writes: sent to the receiver past `Canvas`'s own
    /// implementation, from its superclass (`objc_msgSendSuper`), as
    /// `[super drawRect:r]` is.
    pub super_of: Option<String>,
}

/// The selectors ARC reserves to itself. On an object the program counts,
/// sending one would release (or retain, or free) behind the count's back.
pub const ARC_OWNED_SELECTORS: [&str; 5] =
    ["retain", "release", "autorelease", "dealloc", "retainCount"];

impl Send {
    /// Whether the selector is in `family` by ARC's rule (clang's
    /// `ObjCMethodFamily`): its first keyword, past leading underscores, is the
    /// family's name, or starts with it and continues with anything but a
    /// lowercase letter. So `copy` and `copyWithZone:` are in `copy`, and
    /// `copyright` is not.
    #[must_use]
    pub fn in_family(selector: &str, family: &str) -> bool {
        let first = selector
            .split(':')
            .next()
            .unwrap_or("")
            .trim_start_matches('_');
        first
            .strip_prefix(family)
            .is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_lowercase()))
    }

    /// Whether the message hands back an object the caller owns (+1): ARC's
    /// `alloc`, `new`, `copy`, `mutableCopy` and `init` families.
    #[must_use]
    pub fn returns_owned(selector: &str) -> bool {
        ["alloc", "new", "copy", "mutableCopy", "init"]
            .iter()
            .any(|family| Self::in_family(selector, family))
    }

    /// Whether the message consumes its receiver: the `init` family, whose
    /// method may free the object it was sent to and return another.
    #[must_use]
    pub fn consumes_receiver(selector: &str) -> bool {
        Self::in_family(selector, "init")
    }

    /// The arguments a selector takes: one per colon. `length` takes none,
    /// `initWithUTF8String:` one, and `setObject:forKey:` two.
    #[must_use]
    pub fn arity(selector: &str) -> usize {
        selector.bytes().filter(|&byte| byte == b':').count()
    }

    /// A selector's spelling: identifier characters, where every colon
    /// follows a keyword, and a selector with any colon ends in one. So
    /// `length` and `setObject:forKey:` are selectors, and `upper:case:String`
    /// (a keyword with no argument after two with one) is not. Neither empty,
    /// nor starting with a colon, nor holding a space, which is also what keeps
    /// it safe inside a C string literal.
    #[must_use]
    pub fn is_selector(selector: &str) -> bool {
        let mut keyword = false;
        for byte in selector.bytes() {
            match byte {
                b':' if keyword => keyword = false,
                b'_' | b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => keyword = true,
                _ => return false,
            }
        }
        !selector.is_empty()
            && !selector.as_bytes()[0].is_ascii_digit()
            && (!selector.contains(':') || selector.ends_with(':'))
    }
}

/// A string a foreign function returns, as the declaration describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReturnedString {
    /// `string | null`: C's NULL is `null`. Otherwise a NULL ends the
    /// process, since the declaration promised a string.
    pub nullable: bool,
    /// `@ntsFree`: the function that releases C's copy once it is read.
    /// Absent, the string is borrowed -- C keeps it, and nothing is freed.
    /// Present, the C result is `char *` rather than `const char *`, which is
    /// how C spells a string the caller owns.
    ///
    /// **A wrong tag is far worse than a missing one.** Missing, C's string
    /// leaks, which a leak check sees. Present on a borrowed string, the
    /// program frees memory it does not own: heap corruption, which nothing in
    /// the tree reliably sees. `bind-gir` writes it from GIR's `transfer-
    /// ownership="full"`; a hand-written binding should add it only where the
    /// library's documentation says the caller frees the result.
    pub free: Option<String>,
    /// A NULL-terminated array of strings rather than one, returned as a
    /// `string[]` and copied into one. The free function then takes the
    /// array's own C type -- `g_strfreev(gchar **)` -- where a string's takes
    /// `void *`, which is `g_free`'s and `free`'s.
    pub array: bool,
    /// `StringView` rather than `string`: C returns `const NtsStringView *`,
    /// a view of its own storage at its own width that holds until C is
    /// called again, and the call copies it exactly (`nts_string_from_view`)
    /// -- where a `string` result is UTF-8, scanned for its terminator, and
    /// cannot carry U+0000 or a lone surrogate.
    pub view: bool,
}

/// What one C parameter of a foreign function receives.
/// What a `string` becomes on its way to C: the conversion, its release, and
/// the C type the callee reads. One place names all three, so a call cannot
/// convert with one encoding's helper and release with the other's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Encoding {
    /// `string`: `const char *`, UTF-8 (`nts_string_to_cstring`).
    Utf8,
    /// `Utf16String`: `const uint16_t *`, UTF-16 (`nts_string_to_utf16`) --
    /// Windows' `LPCWSTR`. A two-byte string is lent in place.
    Utf16,
    /// `HString`: the Windows Runtime's `HSTRING`, made for the call and
    /// deleted after it (`nts_string_to_hstring`). An opaque pointer in C.
    HString,
    /// `StringView`: the string itself, lent for the call as an opaque
    /// `const NtsBorrowedString *` that C reads with `nts_string_view`. The
    /// one encoding with no conversion and nothing to give back -- a
    /// reinterpretation of the pointer -- and the one that crosses exactly:
    /// U+0000 and lone surrogates are data, and one-byte text stays one byte.
    View,
}

impl Encoding {
    /// The runtime helper that makes the C string, or `None` for a view,
    /// which is the string itself.
    #[must_use]
    pub const fn to_c(self) -> Option<&'static str> {
        match self {
            Self::Utf8 => Some("nts_string_to_cstring"),
            Self::Utf16 => Some("nts_string_to_utf16"),
            Self::HString => Some("nts_string_to_hstring"),
            Self::View => None,
        }
    }

    /// The runtime helper that gives it back, given the string it came from,
    /// or `None` for a view, which made nothing.
    #[must_use]
    pub const fn release(self) -> Option<&'static str> {
        match self {
            Self::Utf8 => Some("nts_cstring_release"),
            Self::Utf16 => Some("nts_utf16_release"),
            Self::HString => Some("nts_hstring_release"),
            Self::View => None,
        }
    }

    /// The C parameter type: a pointer to const code units, or for a view a
    /// pointer to the opaque string.
    #[must_use]
    pub fn c_type(self) -> Type {
        if self == Self::HString {
            return Type::Pointer(Pointee::Void);
        }
        if self == Self::View {
            return Type::Pointer(Pointee::Const(Box::new(Pointee::Opaque(
                Handle::borrowed_string(),
            ))));
        }
        let unit = match self {
            Self::Utf8 => Scalar::Char,
            Self::Utf16 | Self::HString | Self::View => Scalar::UInt16,
        };
        Type::Pointer(Pointee::Const(Box::new(Pointee::Scalar(unit))))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Role {
    /// The argument as TypeScript passed it, converted to the ABI type.
    Plain,
    /// A TypeScript `string` as a NUL-terminated C string in `Encoding`,
    /// borrowed by the callee for the call and released after it. C that
    /// keeps the pointer past the call must be declared as a pointer instead;
    /// that is the contract of the spelling.
    String(Encoding),
    /// A TypeScript closure -- capturing or not -- as a C function pointer
    /// whose last parameter is the closure's context. `Closure<F>` in
    /// `c:types` when C keeps it (`scoped: false`, released by the notify
    /// that follows), `ScopedClosure<F>` when it is called only during the
    /// call (released after it).
    ///
    /// `bridge` is the signature the closure is called with, context last.
    /// It is the parameter's own C type except for an `ErasedClosure`, whose
    /// parameter is `GLib`'s type-erased `GCallback`, `void (*)(void)`, and
    /// the bridge is converted to it at the call.
    ///
    /// `boxed`: the callback's parameters that are boxed records, which the
    /// bridge boxes (`OpKind::NativeBridge`).
    Closure {
        lifetime: Lifetime,
        bridge: std::sync::Arc<FnPointer>,
        bridging: super::Bridging,
    },
    /// A TypeScript function as an Objective-C block (`Block<F>`): one C
    /// parameter, the block's address. `bridge` is the trampoline's type,
    /// `signature` with the context after it; `signature` is the block's own.
    /// The closure is lent for the call; a callee that keeps the block
    /// copies it, and the copy lends it again.
    Block {
        bridge: std::sync::Arc<FnPointer>,
        signature: std::sync::Arc<FnPointer>,
    },
    /// A TypeScript function as a Windows Runtime delegate (`Delegate<F, IID>`
    /// in `winrt:types`): one C parameter, a COM object whose `Invoke` is the
    /// adapter for `signature` (`HRESULT (*)(void *self, A...)`), holding the
    /// bridge -- `signature` with the context after it -- and the closure,
    /// lent for as long as the object lives. The caller's reference is given
    /// back after the call; a callee that keeps the delegate added its own.
    Delegate {
        bridge: std::sync::Arc<FnPointer>,
        signature: std::sync::Arc<FnPointer>,
        iid: std::sync::Arc<str>,
    },
    /// A TypeScript value where the Windows Runtime takes an `IInspectable`
    /// (`Inspectable`, `winrt:types`): a string, number or boolean boxed as an
    /// `IPropertyValue`, as the Windows Runtime's JavaScript projection boxed
    /// one -- `button.content = "Press"` -- and an object passed as itself.
    /// The box is a reference of the call's, given back after it.
    Box,
    /// The closure's context, the `void *` C hands back to the callback:
    /// `nts_closure_lend(closure)`. Hidden from TypeScript.
    ClosureData,
    /// `void (*)(void *)` that releases the context, called when C lets go:
    /// `nts_closure_notify()`. Hidden from TypeScript.
    ClosureNotify,
    /// A `string[]` as a NULL-terminated `char **` (`CStrings<Q>` in
    /// `c:types`), lent for the call and released after it
    /// (`nts_strings_to_cstrings` / `nts_cstrings_release`).
    Strings,
    /// A `string[]` as the Windows Runtime's block of `HSTRING`s (`HStrings`
    /// in `winrt:types`), its count a parameter of its own: each string lent
    /// for the call as an `HString` argument is, and all given back after it
    /// (`nts_strings_to_hstrings` / `nts_hstrings_release`).
    HStrings,
    /// An array of plain objects as a block of the struct `record`
    /// (`CopiedArray<T>` in `winrt:types`), its count a parameter of its own:
    /// each object copied into the block for the call, which is freed after
    /// it.
    Records(std::sync::Arc<Record>),
    /// A `boolean[]` as the Windows Runtime's block of one-byte booleans
    /// (`Booleans`, `FilledBooleans` in `winrt:types`), its count a
    /// parameter of its own: the array's own elements, which are those bytes
    /// already, lent in place for the call to read or to fill.
    Booleans,
    /// A `T | null` where the Windows Runtime takes an `IReference<T>` --
    /// C#'s `T?` -- of the instantiation `iid` (`@ntsReference`): `null` as
    /// NULL, and a value as a reference made for the call
    /// (`nts_winrt_reference`), of `PropertyValue`'s `property_type` where it
    /// boxes that type, and given back after the call.
    Reference {
        iid: std::sync::Arc<str>,
        value: Referenced,
        property_type: u8,
    },
    /// An array of objects the callee fills (`FilledHandles<H>` in
    /// `winrt:types`), its count a parameter of its own: the array's own
    /// block of handles lent in place, emptied first, so each reference the
    /// callee writes is the array's element. `GetMany`'s `items`.
    FilledHandles,
    /// A `string[]` the callee fills with `HSTRING`s (`FilledStrings`): a
    /// zeroed block of the call's, each `HSTRING` copied into the array's
    /// element after the call and deleted, and the block freed.
    FilledStrings,
    /// An array of plain objects the callee fills with the struct `record`
    /// (`FilledArray<T>`): a zeroed block of the call's, each struct copied
    /// into a new object of the array's after the call, and the block freed.
    FilledRecords(std::sync::Arc<Record>),
    /// A typed array's storage, borrowed in place for the call -- a
    /// `Uint8Array`'s bytes (`CBytes<Q>`) or any typed array's elements
    /// (`CElements<A, Q>`): `nts_view_bytes`, no copy. The view is the
    /// caller's argument, alive across the call, and its storage never moves.
    ///
    /// Carries the element C reads the storage as, which the argument's must
    /// be: a call checked against lib.dom's signature rather than the
    /// binding's can pass another kind of array here (`lend_bytes`).
    Bytes(HirType),
    /// An array of handles as C's array of pointers (`CHandles<H, Q>`): the
    /// array's own element block, lent in place for the call
    /// (`nts_array_handles`), which already holds the pointers C reads. The
    /// array is the caller's argument, given back after the call
    /// (`nts_array_unlend`) so that its last use follows C's read.
    Handles,
    /// The element count of the array in C parameter `array`, which C takes
    /// as a parameter of its own (`Counted<A, L>`). Hidden from TypeScript:
    /// the compiler passes it. `nullable` when the array may be `null`, whose
    /// count is `0` -- `(NULL, 0)` being the one pair that describes no array,
    /// and `GLib`'s documented `g_application_run(app, 0, NULL)`.
    Length { array: usize, nullable: bool },
    /// Where C reports a failure -- `GError **error` -- declared `@ntsThrows`.
    /// A caller that passes a slot reads the error itself; one that leaves the
    /// parameter out gets a zeroed slot of the compiler's, and a failure C
    /// reports there is thrown as an `Error` carrying the message `converter`
    /// makes of it.
    ErrorSlot { converter: String },
    /// One labelled argument: the property `key` of the object literal the
    /// program passes where the binding declares an object-type parameter --
    /// `setFrame(_ frame: CGRect, labels: { display: boolean })`, which is
    /// Swift's `setFrame(_:display:)`. Every label of one parameter is fed by
    /// that one TypeScript argument, and `last` closes the group. The object
    /// is never built: each property is lowered on its own and passed here.
    ///
    /// `inner` is how the property crosses, as a positional parameter of its
    /// type would: `Plain`, a `String`, an `NSString` or an `NSArray`.
    Label {
        key: String,
        last: bool,
        inner: Box<Role>,
    },
    /// A TypeScript `string` where an Objective-C message takes an
    /// `NSString *`, as Swift's `String` crosses: its UTF-16 lent for the
    /// call, an `NSString` made of it (`CFStringCreateWithCharacters`, +1, so
    /// the program's count releases it), and the object passed. Set on a
    /// message's plain `string` parameter where its callee is built; a C
    /// string in a message is `CString`, and a C function's `string` is
    /// still one.
    NSString,
    /// A TypeScript array where an Objective-C message takes an `NSArray *`,
    /// as Swift's `[T]` crosses: an array made of the elements for the call
    /// (+1, so the program's count releases it after), each an object as it
    /// is or, for a `string[]`, an `NSString` made of each string.
    NSArray(Bridged),
    /// A `Map<string, V>` where an Objective-C message takes an
    /// `NSDictionary *`, as Swift's `[String: V]` crosses: a dictionary made
    /// of the entries for the call (+1, released after), each key an
    /// `NSString` and each value the object its box holds, or an `NSString`
    /// made of a string.
    NSDictionary(Bridged),
    /// A `Set<T>` where an Objective-C message takes an `NSSet *`, as Swift's
    /// `Set<T>` crosses: a set made of the elements for the call (+1,
    /// released after), each the object its box holds, or an `NSString` made
    /// of a string.
    NSSet(Bridged),
    /// Where C writes the call's declared result, returning a status instead
    /// (`@ntsHresult`): a slot of the compiler's, read after the call once the
    /// status says it succeeded, as `written` says. Hidden from TypeScript.
    /// `field` is the property of the call's value it is read into, for an
    /// `@ntsHresult out` method; otherwise the slot's value is the call's.
    Result {
        written: Written,
        field: Option<std::sync::Arc<str>>,
    },
    /// The object a call is made on that the declaration does not spell: a
    /// runtime class's static is called on its activation factory, which the
    /// call supplies. Hidden from TypeScript, and fed by the call site.
    Receiver,
    /// A composable factory's outer object: NULL, since the class is made as
    /// itself and not as the base of an object of the program's. Hidden from
    /// TypeScript.
    Outer,
    /// Where a composable factory writes the inner object: a slot of the
    /// compiler's, whose object -- if the factory wrote one -- is released
    /// after the call, as nothing of the program holds it. Hidden from
    /// TypeScript.
    Inner,
    /// Where a Windows Runtime call writes the element count of the array it
    /// hands back (`ReceiveArray`), just before the slot for the array itself
    /// (`Written::Received`), which is read with it. Hidden from TypeScript.
    ReceivedCount,
    /// A struct the program holds as a plain object (`Copied<T>`, in
    /// `winrt:types`), passed by value: copied field by field into storage in
    /// the frame for the call -- each string an `HSTRING` made for it and
    /// deleted after, as a `Role::String(Encoding::HString)` is.
    Copied,
}

/// What C writes to an `@ntsHresult` call's result slot, which decides how the
/// slot is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Written {
    /// The declared result as it is: a handle, or a C scalar.
    Value,
    /// An `HSTRING` the caller owns, copied into a `string` and deleted.
    HString,
    /// A Windows Runtime `boolean`, one byte, read as `!= 0`.
    Bool,
    /// An object the program reads as `Inspectable`: the `IInspectable` the
    /// slot holds, unboxed by the runtime (`nts_winrt_unbox`) into the
    /// string, number or boolean an `IPropertyValue` holds, and otherwise the
    /// object itself -- as the Windows Runtime's JavaScript projection read
    /// one. Read into an erased value, which owns the reference written.
    Boxed,
    /// A struct (`ByValue<T>`), written into the slot, which is the record's
    /// storage and the value: the slot's rules are the result's, as a C
    /// function's record result is in the local it was written into. So
    /// `native_storage::check` refuses it returned, stored or captured (the
    /// escape rule; probed: NTS2006 at the `return` and at the field store),
    /// and carried to a loop's next iteration (`native_storage::carried`);
    /// read after the call's `HRESULT` test in the iteration that made it,
    /// as `child.desiredSize` is in a panel's measure loop, it is allowed.
    Record,
    /// An array the callee allocated (`ReceiveArray`): the slot holds its
    /// `CoTaskMemAlloc`'d elements and the `Role::ReceivedCount` slot before
    /// it their count. Read as a typed array of element kind `kind`
    /// (`NTS_ELEMENT_*`, `builtin::element_kind`), a copy the program owns,
    /// and the block freed (`nts_winrt_received`).
    Received { kind: u32 },
    /// An array of objects the callee allocated (`ReceiveArray` of
    /// interfaces): the slot holds its block of interface pointers, each +1,
    /// and the `Role::ReceivedCount` slot before it their count. Read as an
    /// array of the program's, made for them and owning each, and the block
    /// freed (`nts_winrt_received_handles`).
    ReceivedHandles,
    /// An array of strings the callee allocated (`ReceiveArray` of
    /// `HSTRING`s): each copied into a `string` of an array of the program's
    /// and deleted, and the block freed (`nts_winrt_received_strings`).
    ReceivedStrings,
    /// An array the callee allocated (`ReceiveArray`) of elements each copied
    /// into an array of the program's, and the block freed: structs, each
    /// into a new object (`Copied<T>`), or one-byte booleans, into a
    /// `boolean[]`. The element is the slot's pointee.
    ReceivedElements,
    /// A struct the program reads as a plain object (`Copied<T>`): the slot
    /// is the struct, copied field by field into a new object of the
    /// result's type -- each `HSTRING` into a `string`, and deleted, since
    /// the caller owns a returned struct's strings. The slot is dead after,
    /// so none of `Record`'s storage rules reach the program.
    Copied,
    /// An `IReference<T>` -- C#'s `T?` -- the program reads as `T | null`,
    /// as the Windows Runtime's JavaScript projection read one: the slot
    /// holds the reference, `null` where none was written, and otherwise its
    /// `get_Value` (slot 6) is read into a local of the call's as `T` is
    /// read, and the reference given back.
    Reference(Referenced),
}

/// One parameter `@ntsReference` names: a `T | null` crossing as the
/// `IReference<T>` of `iid`, made through `PropertyValue` for
/// `property_type` where it boxes one (1 to 19), and by the runtime otherwise
/// (20, `OtherType`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    pub parameter: String,
    pub iid: std::sync::Arc<str>,
    pub property_type: u8,
}

/// `@ntsReference <parameter> <IID> <PropertyType> ...`, as triples.
pub fn parse_references(text: &str) -> Result<Vec<Reference>, String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() || !words.len().is_multiple_of(3) {
        return Err(format!(
            "@ntsReference `{text}` that is not `<parameter> <IID> <PropertyType>` triples"
        ));
    }
    words
        .chunks(3)
        .map(|triple| {
            let property_type = triple[2]
                .parse::<u8>()
                .ok()
                .filter(|kind| (1..=20).contains(kind))
                .ok_or_else(|| {
                    format!(
                        "@ntsReference `{text}` whose PropertyType `{}` is not 1 to 20",
                        triple[2]
                    )
                })?;
            Ok(Reference {
                parameter: triple[0].to_owned(),
                iid: triple[1].into(),
                property_type,
            })
        })
        .collect()
}

/// What an `IReference<T>` holds, as [`Written::Reference`] reads it: a
/// one-byte boolean, a C scalar (a number, an enum), an `HSTRING`, or a
/// struct copied into a plain object -- the one `T` names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Referenced {
    Bool,
    Scalar(Scalar),
    HString,
    Copied,
}

/// A written result of TypeScript type `T | null` where `T` is a value an
/// `IReference<T>` holds -- no object, which is its own reference -- and
/// what that `T` is.
fn referenced(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<Referenced> {
    let kind = |id: TypeId| snapshot.types.get(id.0 as usize).map(|record| &record.kind);
    let TypeKind::Union(members) = kind(ty)? else {
        return None;
    };
    if !members
        .iter()
        .any(|member| matches!(kind(*member), Some(TypeKind::Null)))
    {
        return None;
    }
    let present: Vec<TypeId> = members
        .iter()
        .copied()
        .filter(|member| !matches!(kind(*member), Some(TypeKind::Null)))
        .collect();
    // `boolean | null` is `true | false | null` to the checker.
    let boolean = |id: &TypeId| {
        matches!(
            kind(*id),
            Some(TypeKind::Boolean | TypeKind::Literal(LiteralValue::Boolean(_)))
        )
    };
    if !present.is_empty() && present.iter().all(boolean) {
        return Some(Referenced::Bool);
    }
    let [value] = present.as_slice() else {
        return None;
    };
    let value = *value;
    if string_encoding(snapshot, value) == Some(Encoding::HString) {
        return Some(Referenced::HString);
    }
    if schema::copied(snapshot, value).is_some() {
        return Some(Referenced::Copied);
    }
    match abi_type(snapshot, value)? {
        Type::Scalar(scalar) => Some(Referenced::Scalar(scalar)),
        _ => None,
    }
}

/// What an array crossing an Objective-C message holds, as Swift bridges
/// `[T]`: objects of a class a binding declares, or strings, each of which is
/// an `NSString` on the other side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bridged {
    Object(Pointee),
    String,
}

/// The labels of a parameter declared as an object type literal --
/// `labels: { display: boolean }` -- in the order the literal declares them,
/// which is the order the arguments are passed in. Only an anonymous object
/// type, which the checker records with no symbol, and only required fields:
/// an interface names a type a program builds and passes around, where a label
/// list is the call's own spelling, as Swift's is. Such a parameter had no
/// native ABI before, so nothing that compiled reads differently.
pub(crate) fn labels_of(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<Vec<(String, TypeId)>> {
    let record = snapshot.types.get(ty.0 as usize)?;
    let TypeKind::Object { properties } = &record.kind else {
        return None;
    };
    if record.symbol.is_some() || properties.is_empty() {
        return None;
    }
    // Not a marker: `Opaque<T>`, `Class<...>`, a closure's or a brand's are
    // anonymous object types too, made of readonly `__`-named properties, and
    // each is already a type of its own here. A label is an ordinary name.
    if properties.iter().any(|p| {
        p.readonly
            || p.name
                .public_name()
                .is_some_and(|name| name.starts_with("__"))
    }) || pointer(snapshot, ty).is_some()
        || is_layout(snapshot, ty)
    {
        return None;
    }
    properties
        .iter()
        .map(|p| {
            let name = p.name.public_name()?;
            (p.kind == MemberKind::Field && !p.optional).then(|| (name.to_owned(), p.ty))
        })
        .collect()
}

/// "This has no native ABI type", **as a noun phrase**.
///
/// `hir::lower`'s `unsupported` interpolates a message into "… is not supported
/// by this lowering yet", and its own doc states that rule and gives this exact
/// failure as the example. These two messages ended in *advice*, so the Windows
/// lane read
///
/// ```text
/// use a c_int/Float64 brand, boolean, or string is not supported by this
/// lowering yet
/// ```
///
/// which is a missing word rather than a diagnostic. The advice moves inside the
/// sentence so it still ends on the thing that is unsupported, and both messages
/// are built here so they cannot drift apart again.
fn no_abi_type(
    snapshot: &SemanticSnapshot,
    ty: TypeId,
    function: &str,
    parameter: Option<&str>,
) -> String {
    let mut path = TypePath::default();
    let _ = abi_type_within(snapshot, ty, &mut path);
    if path.recursive {
        let what =
            parameter.map_or_else(|| "return".to_owned(), |name| format!("parameter `{name}`"));
        return format!(
            "foreign function `{function}`'s {what}, a type that refers to itself and has no C ABI"
        );
    }
    // Named for the rule it breaks rather than for what else it could be.
    if let Some(record) = schema::string_struct_as_storage(snapshot, ty) {
        let what =
            parameter.map_or_else(|| "return".to_owned(), |name| format!("parameter `{name}`"));
        return format!(
            "foreign function `{function}`'s {what}, `{record}` as storage -- a struct holding a Windows Runtime string, which is only ever `Copied<T>`,"
        );
    }
    let wants =
        "a kind from `@nts/scalars` (`Int32`, `c_int`, `Float64` ...), a boolean, or a string";
    match parameter {
        Some(name) => format!(
            "foreign function `{function}`'s parameter `{name}` (which wants {wants}), a type with no native ABI"
        ),
        None => format!(
            "foreign function `{function}`'s return (which wants {wants}, or void), a type with no native ABI"
        ),
    }
}

impl Function {
    /// A COM method the compiler calls itself, through slot `slot` of the
    /// table of its first argument: `HRESULT (void *self, ...)`, answered as
    /// the status, which the caller checks. What reads an `IReference<T>`'s
    /// `get_Value`, which no declaration of the program's names.
    pub(crate) fn vtable_method(name: &str, slot: u32, parameters: Vec<Type>) -> Self {
        let count = parameters.len();
        Self {
            thunk: None,
            name: name.to_owned(),
            convention: Convention::C,
            parameters,
            result: Type::Scalar(Scalar::Int32),
            // A COM method keeps nothing of what it is passed but a reference
            // it counts, which is not what this is asked for.
            retention: vec![Retention::NotRetained; count],
            variadic: None,
            declared_at: None,
            roles: vec![Role::Plain; count],
            returns_string: None,
            returns_array: None,
            returns_dictionary: None,
            returns_set: None,
            send: None,
            returns_owned: false,
            consumes: Vec::new(),
            frameworks: Vec::new(),
            libraries: Vec::new(),
            defaults: Vec::new(),
            result_as: None,
            vtable: Some(Vtable {
                slot,
                method: name.to_owned(),
                factory: None,
            }),
            hresult: false,
            result_as_number: false,
        }
    }

    /// A receiver the call supplies, as C parameter 0 (`Role::Receiver`): a
    /// runtime class's static, called on its factory. No argument feeds it,
    /// so a declared parameter's argument index is its index in the
    /// declaration at every caller of [`Function::c_index`]. **Every C index
    /// already recorded moves up one** -- a count's array, a default, a
    /// consumed parameter. A count left pointing at its old index found itself
    /// rather than the bytes, and the call passed no count at all.
    pub fn prepend_receiver(&mut self, receiver: Type) {
        self.parameters.insert(0, receiver);
        self.roles.insert(0, Role::Receiver);
        self.retention.insert(0, Retention::Unknown);
        for role in &mut self.roles {
            if let Role::Length { array, .. } = role {
                *array += 1;
            }
        }
        for (at, _) in &mut self.defaults {
            *at += 1;
        }
        for at in &mut self.consumes {
            *at += 1;
        }
    }

    /// Every C parameter in order: its role, and the TypeScript argument that
    /// feeds it -- `None` for the context slots no declaration spells.
    ///
    /// **The one derivation of that mapping.** Lowering walks this to build the
    /// arguments, and [`Function::c_index`] reads it to place an
    /// `@ntsNoEscape`; two walks deciding separately which slots are hidden
    /// would disagree the first time a role is added.
    pub fn slots(&self) -> impl Iterator<Item = (usize, Role, Option<usize>)> + '_ {
        let mut ts = 0;
        self.roles.iter().enumerate().map(move |(at, role)| {
            let fed = match role {
                Role::ClosureData
                | Role::ClosureNotify
                | Role::Length { .. }
                | Role::Result { .. }
                | Role::ReceivedCount
                | Role::Receiver
                | Role::Outer
                | Role::Inner => None,
                Role::Plain
                | Role::NSString
                | Role::NSArray(_)
                | Role::NSDictionary(_)
                | Role::NSSet(_)
                | Role::String(_)
                | Role::Closure { .. }
                | Role::Block { .. }
                | Role::Delegate { .. }
                | Role::Box
                | Role::Strings
                | Role::HStrings
                | Role::Records(_)
                | Role::Booleans
                | Role::Reference { .. }
                | Role::FilledHandles
                | Role::FilledStrings
                | Role::FilledRecords(_)
                | Role::Bytes(_)
                | Role::Handles
                | Role::Copied
                | Role::ErrorSlot { .. } => {
                    ts += 1;
                    Some(ts - 1)
                }
                Role::Label { last, .. } => {
                    let fed = ts;
                    if *last {
                        ts += 1;
                    }
                    Some(fed)
                }
            };
            (at, role.clone(), fed)
        })
    }

    /// The C parameter the `ts`th TypeScript parameter lands in.
    #[must_use]
    pub fn c_index(&self, ts: usize) -> Option<usize> {
        self.slots()
            .find(|(_, _, fed)| *fed == Some(ts))
            .map(|(at, _, _)| at)
    }
}

/// What a foreign call keeps of one argument after it returns.
///
/// **`Unknown` is not "may be retained" spelled pessimistically.** It is the
/// absence of a claim, and keeping it distinct from a proved one is the whole
/// content of this type: collapse them and an optimizer has a permission nobody
/// established. Every analysis must assume the worst from `Unknown`, and that
/// is a different statement from having been told the worst is true.
///
/// One axis today because one axis is what the published calls need. A pointer
/// the callee does not keep and a callback the callee does not call later are
/// the same fact about two kinds of value: *nothing of this argument outlives
/// the call*. When a binding needs reads-versus-writes, or acquisition and
/// release, those are further axes and belong beside this one rather than
/// inside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retention {
    /// Nothing was established. The callee may keep, free, reallocate or
    /// invalidate the argument, and may call it after returning.
    Unknown,
    /// Authored: no address into the argument is retained or returned, it is
    /// not freed, reallocated or invalidated, and if it is a callback it is not
    /// called after this call returns.
    ///
    /// Non-retention alone would not be enough for a pointer -- freeing it
    /// invalidates it just as surely as keeping it -- which is why the
    /// contract names those too.
    NotRetained,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Convention {
    C,
    Nts,
    /// Not called but read: the symbol is an extern variable of the result's
    /// type, and the "call" takes no arguments and answers its value -- a
    /// framework's constant, `UITextFieldTextDidChangeNotification`, which a
    /// binding declares as a static getter tagged with its C name.
    Variable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Type {
    Pointer(Pointee),
    Scalar(Scalar),
    Bool,
    Void,
    /// NTS references retain their declared payload for analyses. Their C
    /// spelling is the runtime's fixed struct, never a program-local layout.
    Managed(ManagedType),
    Erased,
    BigInt,
    /// A C function pointer, `int (*)(const void *, const void *)`.
    ///
    /// Spelled in a binding as an ordinary TypeScript function type. At a C ABI
    /// boundary a function-typed parameter can mean nothing else, so no wrapper
    /// type is invented for it; what a *value* of this type is on the TS side is
    /// a separate question, answered where the call is lowered, because a
    /// TypeScript function and a C code pointer are not interchangeable and the
    /// bridge between them has to exist somewhere visible.
    FnPointer(std::sync::Arc<FnPointer>),
    /// A record passed or returned **by value**: `NSRect frame`, not
    /// `NSRect *frame`. Written `ByValue<T>` in a binding.
    ///
    /// TypeScript holds a record only as storage, so this is carried in HIR as
    /// a pointer to that storage -- its [`Type::representation`] -- and the
    /// value crosses at the call. An argument is read from the storage the
    /// caller points at, and C copies it. A result is written into a
    /// `NativeLocal` the lowering makes, which is the call's **last HIR
    /// argument**: sret, said in HIR. So the local's lifetime rules --
    /// no escape, no loop, no suspension -- are the result's, unchanged.
    ///
    /// Plain bytes only: [`by_value_record_is_passable`] refuses a record
    /// holding a counted handle, which would make a copy an ownership edge.
    Record(std::sync::Arc<Record>),
}

/// The shape of a C function pointer, and the name its typedef gets.
///
/// C spells a function pointer as a *declarator* wrapped around the name --
/// `int (*cmp)(void)` -- which does not fit anywhere a type is written before a
/// name. Every use therefore goes through a typedef, and the name is derived
/// from the shape so that two identical signatures reach the same one and two
/// different signatures cannot collide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FnPointer {
    pub name: String,
    pub parameters: Vec<Type>,
    pub result: Box<Type>,
}

/// Ordered and hashed **by the derived name**, which `spell` makes a function
/// of the shape alone -- so two of these compare and hash equal exactly when
/// they are equal, and `spell` is the only thing that ever sets a name.
///
/// By hand rather than derived, because deriving would demand `Hash` and `Ord`
/// on `native::Type` and from there on every managed type it can hold, which is
/// a lot of trait surface for an ordering whose only job is to let a `Pointee`
/// sit in a `BTreeSet`.
impl std::hash::Hash for FnPointer {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.name.hash(state);
    }
}

impl PartialOrd for FnPointer {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for FnPointer {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.name.cmp(&other.name)
    }
}

impl FnPointer {
    /// A typedef name derived from the signature itself.
    ///
    /// Not a counter: a counter depends on visit order, so the same signature
    /// would get different names in two programs and the emitted C would differ
    /// for no reason. This is a function of the shape alone.
    #[must_use]
    pub fn spell(parameters: Vec<Type>, result: Type) -> Self {
        let mut name = String::from("__nts_cfn");
        for part in std::iter::once(&result).chain(parameters.iter()) {
            name.push('_');
            for byte in part.c_type().bytes() {
                match byte {
                    b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => name.push(byte as char),
                    b'*' => name.push('p'),
                    _ => name.push('_'),
                }
            }
        }
        Self {
            name,
            parameters,
            result: Box::new(result),
        }
    }

    /// `int (*NAME)(const void *, const void *)`, as a whole typedef.
    #[must_use]
    pub fn typedef(&self) -> String {
        let parameters = if self.parameters.is_empty() {
            "void".to_owned()
        } else {
            self.parameters
                .iter()
                .map(Type::c_type)
                .collect::<Vec<_>>()
                .join(", ")
        };
        format!(
            "typedef {} (*{})({parameters});",
            self.result.c_type(),
            self.name
        )
    }

    /// `int (**)(int)` -- a pointer *to* one, with no typedef in it.
    ///
    /// The extra `*` goes inside the parentheses, where the declarator is.
    /// The witness needs this for `_Generic` on the address of a member that
    /// holds a callback: it does not include `program.h`, so `__nts_cfn_int_int *`
    /// names nothing there -- which is what it emitted, and what the witness
    /// refused.
    #[must_use]
    pub fn anonymous_pointer(&self) -> String {
        self.anonymous().replacen("(*)", "(**)", 1)
    }

    /// `int (*)(int)` -- the same shape with no name and no typedef in it.
    ///
    /// The witness needs this and the typedef cannot serve. It deliberately
    /// does not include `program.h`, which is where the typedef is defined, so
    /// a prototype it re-declares has to spell the shape out or name something
    /// that does not exist there. That is what it did: `native-callback`'s
    /// witness said `extern int apply_twice(__nts_cfn_int_int, int);` and had never
    /// been compiled, because that example had no file that included it.
    #[must_use]
    pub fn anonymous(&self) -> String {
        let parameters = if self.parameters.is_empty() {
            "void".to_owned()
        } else {
            self.parameters
                .iter()
                .map(Type::c_type_expanded)
                .collect::<Vec<_>>()
                .join(", ")
        };
        format!("{} (*)({parameters})", self.result.c_type_expanded())
    }
}

impl Type {
    /// The C spelling with every typedef expanded in place.
    ///
    /// Differs from [`Type::c_type`] only for a function pointer, and only
    /// where the typedef is not in scope. Everywhere in `program.c` it is, and
    /// the typedef is the better spelling -- this is for the one consumer that
    /// cannot see it.
    #[must_use]
    pub fn c_type_expanded(&self) -> String {
        match self {
            Self::FnPointer(signature) => signature.anonymous(),
            other => other.c_type().into_owned(),
        }
    }
}

/// Native memory has a declared element layout, independently of ownership.
/// An opaque tag identifies a foreign object but permits no memory access.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Pointee {
    /// A C struct this program holds only pointers to, by its tag.
    Opaque(Handle),
    Scalar(Scalar),
    /// `T name : width` -- a member occupying `width` bits of a `T`-sized
    /// storage unit, packed with the bit-fields beside it.
    ///
    /// **No offset of its own**, and that is the whole difficulty: a `Field`
    /// carries a name and a type, and where it sits comes from the order the
    /// fields are written. That works because every other member starts on a
    /// byte. `layout` allocates bits for these instead, following the rule the
    /// platform ABI states, and the generator's existing self-check -- the
    /// recomputed layout against clang's own dump -- is what says the rule was
    /// applied correctly, on real headers rather than on an argument.
    ///
    /// `offsetof` and `&` are both illegal on one in C, so unlike every other
    /// member this cannot be checked by the witness at compile time. What the
    /// witness can still assert is the enclosing record's `sizeof`, which a
    /// misallocated run of bit-fields changes.
    Bits {
        unit: Scalar,
        width: u32,
    },
    /// `T name[]` at the end of a record -- C's *flexible array member*.
    ///
    /// Storage with no extent. It is placed at its element's alignment and
    /// raises the record's, and contributes **zero bytes**: `struct cmsghdr` is
    /// 16 bytes and `offsetof(struct cmsghdr, __cmsg_data)` is also 16.
    ///
    /// Distinct from `Array { length: 0 }`, which would lay out identically and
    /// spell differently: C writes `T name[]`, a zero-length array is a GNU
    /// extension, and `_Generic` wants `T (*)[]` against `T (*)[0]`. A count of
    /// zero on the surface would also be a claim -- that there are none --
    /// where the truth is that the count is not in the type at all. It comes
    /// from somewhere else; for `cmsghdr` it is `cmsg_len`, and no part of this
    /// can know that.
    Flexible(Box<Pointee>),
    Record(std::sync::Arc<Record>),
    Pointer(Box<Pointee>),
    /// C's `void`, as the pointee of a `void *`. Storage of unstated element
    /// type: an address a callee interprets, carrying no extent and nothing
    /// this program may read or write through.
    ///
    /// Distinct from [`Opaque`], which names a type some header defines and
    /// this program merely cannot see into. `void` names no type at all, so
    /// two `void *` say nothing about pointing at the same kind of thing.
    ///
    /// Spelled `Ptr<void>`. Its unknown marker admits typed storage through
    /// TypeScript's own variance, without an element projection. `Ptr<any>`
    /// retains its any marker and is deliberately not a native pointer.
    Void,
    /// `const T`, as the pointee of a `const T *`.
    ///
    /// A restriction on access *through this view*, and nothing more. It is not
    /// a claim that the storage is immutable, nor that no one else holds a
    /// mutable pointer to it: `const` in C constrains the holder, not the
    /// memory. Saying otherwise would be an ownership promise with no checker
    /// behind it.
    ///
    /// Spelled `ConstPtr<T>`, which a `Ptr<T>` satisfies and which does not
    /// satisfy a `Ptr<T>` -- TypeScript's own assignability, giving exactly C's
    /// qualification conversion in the one direction C allows. Writing through
    /// one is a type error before lowering sees it (`TS2542`, "only permits
    /// reading"); lowering refuses it again rather than trusting that.
    Const(Box<Pointee>),
    /// `T[N]` stored inline, as a struct member is: `char name[65]`.
    ///
    /// The length is part of the type because it is part of the *layout* --
    /// `struct utsname` is five of these and its size is nothing without them.
    /// A pointer to one is not this; this is the storage itself, which is why
    /// it appears as a member and decays to a pointer when read.
    Array {
        element: Box<Pointee>,
        length: u32,
    },
    /// A C **function**, which is what a function pointer points at.
    ///
    /// The function and not the pointer, so the surrounding convention holds:
    /// `NativePointer(P)` spells `P *`, and `NativePointer(FnPointer)` is
    /// therefore `int (*)(int)` -- which is exactly `__nts_cfn_int_int`, the
    /// typedef, because C has no other spelling where a type precedes a name.
    ///
    /// A struct member holding a callback is `Pointer(FnPointer)`: a pointer
    /// to a function. Then `&p->run` is `NativePointer(Pointer(FnPointer))`
    /// and spells `__nts_cfn_int_int *`, which is what it is. Reading this variant
    /// as "the pointer" instead made those two the same type, and the emitted
    /// `v5 = &v0->run` was declared `__nts_cfn_int_int` and subscripted.
    FnPointer(std::sync::Arc<FnPointer>),
    /// A view of the same thing that promises no alignment.
    ///
    /// Produced by taking the address of a member of a **packed** record, and a
    /// distinct type because in C it is one: `uint32_t *` promises four-byte
    /// alignment and a member at offset 4 of a 12-byte `struct epoll_event`
    /// does not have it. Reading through the aligned spelling is undefined, and
    /// clang says so rather than guessing -- `taking address of packed member`
    /// is a correctness warning, not a style one.
    ///
    /// It has to be on the *type* rather than on the field-address operation,
    /// because the operation is not where it is spent: the load and the store
    /// happen through the pointer value, one op later, and a backend reading
    /// only that value would have to trace it back to learn what it points at.
    Unaligned(Box<Pointee>),
}

/// An opaque pointee: the C struct tag, and the tags it may become without a
/// cast.
///
/// `ancestors` is root first and excludes `tag` -- a `GtkButton` is
/// `_GtkButton` with `["_GObject", "_GInitiallyUnowned", "_GtkWidget"]`. Empty
/// for a plain `Opaque<"Counter">`, which converts to nothing but itself.
/// Read from `Class<Tag, Parent>` in `c:types`, whose chain TypeScript already
/// checks for assignability; this is the second of those two guards.
///
/// Dereferences to the tag, which is what every C spelling of it needs.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Handle {
    pub tag: String,
    pub ancestors: Vec<String>,
    /// Whose object this is, which decides whether the program counts it.
    pub family: Family,
    /// A `GObject` interface (`GObjectInterface<Tag, Prerequisite>`): `tag` is
    /// the interface's, `ancestors` its prerequisite's chain with the
    /// prerequisite last. Any handle extending that chain converts to it --
    /// the checker has already required that it implements the interface.
    pub interface: bool,
    /// How C names the type: by its struct tag, or by a typedef.
    pub spelling: Spelling,
}

/// How C names a handle's type -- `struct _GtkWidget *` or `GTestLogMsg *`.
///
/// **A typedef where there is no tag to write**: `typedef struct { ... }
/// GTestLogMsg;` gives the struct none, so `struct GTestLogMsg` names
/// nothing. And **a typedef where the tag is not a struct's**: `typedef union
/// _GMutex GMutex;` makes `GMutex *` the same type to C as `union _GMutex *`,
/// so a union needs no spelling of its own. `Typedef<H>` in `c:types` says
/// which, as it does for a record; nothing in the handle's tag can.
///
/// Only the C backends spell a handle, and only C's text differs: every
/// backend holds one as a pointer either way.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Spelling {
    #[default]
    Tag,
    Typedef,
}

/// The object system a handle belongs to.
///
/// A plain enum on purpose, where a flag would do for two members. Each object
/// system with its own reference count is one more arm, whose answer is a pair
/// of functions in [`Family::counting`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Family {
    /// A C pointer the program never counts: its library's own functions
    /// create and destroy it, and the binding calls them by hand.
    #[default]
    C,
    /// An Objective-C object: `ObjcClass<Tag, Parent>`, retained and released
    /// with the ARC entry points under the reference-counting provider.
    Objc,
    /// A `GObject`: `GObjectClass<Tag, Parent>`, counted with `GLib`'s own
    /// pair under the reference-counting provider.
    GObject,
    /// A COM object (`ComClass`): counted by `IUnknown::AddRef` and
    /// `Release`, which are slots 1 and 2 of its table rather than symbols,
    /// so the pair is the runtime's shims (`nts_com_addref`/`nts_com_release`).
    Com,
    /// An object a host's collector owns and finds on the native stack
    /// (`HostClass`): Blink's Oilpan, which scans the stack conservatively
    /// at every collection that can run under a native call. The binding
    /// names the pair that roots and unroots one, so the compiler knows no
    /// host. See [`Family::stack_rooted`] for what the stack buys.
    Host(HostFamily),
}

/// A host family's pair, by its place in a process-wide table of the pairs
/// bindings have declared: two bytes, so a `Handle` -- inside every `HirType`
/// that points at one -- is no larger for carrying a family the compiler does
/// not know. Names the symbols that root and unroot one of its objects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HostFamily(u16);

type HostPairs = Vec<(&'static str, &'static str)>;

fn host_pairs() -> std::sync::MutexGuard<'static, HostPairs> {
    static PAIRS: std::sync::OnceLock<std::sync::Mutex<HostPairs>> = std::sync::OnceLock::new();
    PAIRS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl HostFamily {
    /// The family whose pair is `retain`/`release`: the same one for the
    /// same pair, wherever a binding names it. The symbols are kept for the
    /// life of the process, once each, so the table is bounded by the pairs
    /// the program's bindings declare.
    ///
    /// # Panics
    ///
    /// Past 65,536 distinct pairs in one process.
    #[must_use]
    pub fn of(retain: &str, release: &str) -> Self {
        let mut pairs = host_pairs();
        if let Some(at) = pairs
            .iter()
            .position(|(r, l)| *r == retain && *l == release)
        {
            return Self(u16::try_from(at).expect("a host family's index fits its width"));
        }
        let keep = |name: &str| -> &'static str { Box::leak(name.to_owned().into_boxed_str()) };
        pairs.push((keep(retain), keep(release)));
        Self(
            u16::try_from(pairs.len() - 1).expect("fewer than 65,536 host families in one process"),
        )
    }

    /// The symbol that roots one of this family's objects.
    #[must_use]
    pub fn retain(self) -> &'static str {
        host_pairs()[usize::from(self.0)].0
    }

    /// The symbol that unroots one.
    #[must_use]
    pub fn release(self) -> &'static str {
        host_pairs()[usize::from(self.0)].1
    }
}

/// The two functions a counted handle is retained and released with. Both
/// take the object; `retain` hands it back, as `objc_retain` and
/// `g_object_ref` do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Counting {
    pub retain: &'static str,
    pub release: &'static str,
    /// Whether the pair takes `NULL` quietly, as `objc_retain(nil)` does. A
    /// count on a handle that may be null -- a field's old value, a nullable
    /// result -- otherwise goes through a guard each backend defines once
    /// ([`Counting::guarded`]): `g_object_unref(NULL)` is a critical, and an
    /// abort under `G_DEBUG=fatal-criticals`.
    pub null_safe: bool,
}

impl Counting {
    /// The function a backend calls for `retain` or `release`: the pair's own
    /// where it is null-safe, and otherwise the guard it defines around it.
    #[must_use]
    pub fn called(&self, retain: bool) -> String {
        let name = if retain { self.retain } else { self.release };
        if self.null_safe {
            name.to_owned()
        } else {
            Self::guarded(name)
        }
    }

    /// The guard around `name`: `__nts_guarded_g_object_unref`.
    #[must_use]
    pub fn guarded(name: &str) -> String {
        format!("__nts_guarded_{name}")
    }
}

impl Family {
    /// Whether a handle of this family is alive while it is on the native
    /// stack, with nothing done for it: the host's collector scans the stack.
    ///
    /// So a handle a foreign call returns is borrowed even when the program
    /// reads it, and is counted only where it leaves the stack -- a store,
    /// a capture, an `await`, a return to C -- which the counting pass does
    /// already for every counted family. Holding a count for a value on the
    /// stack would root it twice. A never-free program counts nothing, so it
    /// cannot keep one off the stack, and is refused (`refuse_host_handles` in `hir`).
    #[must_use]
    pub const fn stack_rooted(self) -> bool {
        matches!(self, Self::Host(_))
    }

    /// Whether this family's objects hold closures the program lends them: a
    /// `GObject` holds each of its signal handlers'. A cycle through one is
    /// then possible -- a handler capturing its own instance -- so a layout
    /// holding one is cyclic, and the runtime is told the family of each such
    /// slot (see `NtsHolders` in `nts_runtime.h`).
    #[must_use]
    pub const fn holds_closures(self) -> bool {
        matches!(self, Self::GObject)
    }

    /// The family as a name a program's output can carry -- a descriptor's,
    /// read by debuggers and the collector's diagnostics: the object system,
    /// or for a host family the binding's retain symbol, which is what tells
    /// two hosts apart. Not `Debug`, which quotes a host's pair.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::C => "C",
            Self::Objc => "Objc",
            Self::GObject => "GObject",
            Self::Com => "Com",
            Self::Host(host) => host.retain(),
        }
    }

    /// `NTS_FAMILY_*` in `nts_runtime.h`: what a foreign slot says it holds,
    /// for a family the runtime asks more of than a release.
    #[must_use]
    pub const fn runtime_id(self) -> u32 {
        match self {
            Self::GObject => 1,
            Self::C | Self::Objc | Self::Com | Self::Host(_) => 0,
        }
    }

    /// How this family's objects are counted, or `None` when the program does
    /// not count them. The one place a family's functions are named: the
    /// ownership pass asks it whether to count, and each backend asks it
    /// what to call.
    #[must_use]
    pub fn counting(self) -> Option<Counting> {
        match self {
            Self::C => None,
            Self::Objc => Some(Counting {
                retain: "objc_retain",
                release: "objc_release",
                null_safe: true,
            }),
            // `ref_sink`, as glib-rs takes a borrowed object: a plain ref on
            // an ordinary one, and on a new widget -- born floating, handed
            // back transfer-none -- the floating reference itself, which
            // otherwise nothing would ever drop.
            Self::GObject => Some(Counting {
                retain: "g_object_ref_sink",
                release: "g_object_unref",
                null_safe: false,
            }),
            Self::Com => Some(Counting {
                retain: "nts_com_addref",
                release: "nts_com_release",
                null_safe: true,
            }),
            // Not null-safe, as no promise about a host's pair is made: a
            // nullable handle's count goes through the guard.
            Self::Host(host) => Some(Counting {
                retain: host.retain(),
                release: host.release(),
                null_safe: false,
            }),
        }
    }
}

/// The box a promise holds a counted handle of `family` in: its type, the
/// root every handle of the family upcasts to, which the box holds it as, and
/// the box's name. One box serves a family, and its release is the family's.
/// `None` for a family with no box.
#[must_use]
pub fn handle_box(family: Family) -> Option<(super::TypeId, Pointee, &'static str)> {
    match family {
        Family::GObject => Some((
            super::TypeId(super::HANDLE_BOX_GOBJECT),
            gobject_root(),
            "HandleBoxGObject",
        )),
        Family::Objc => Some((
            super::TypeId(super::HANDLE_BOX_OBJC),
            Pointee::Opaque(Handle {
                tag: "NSObject".to_owned(),
                ancestors: Vec::new(),
                family: Family::Objc,
                interface: false,
                spelling: Spelling::Tag,
            }),
            "HandleBoxObjc",
        )),
        // `interface` is `GObjectInterface`'s mark (`__c_interface`), not
        // "a COM interface": every Windows Runtime handle is one of those.
        Family::Com => Some((
            super::TypeId(super::HANDLE_BOX_COM),
            Pointee::Opaque(Handle {
                tag: "IInspectable".to_owned(),
                ancestors: Vec::new(),
                family: Family::Com,
                interface: false,
                spelling: Spelling::Tag,
            }),
            "HandleBoxCom",
        )),
        // No box yet: a host family has no root type the compiler knows, so
        // a promise settling with one is refused by name.
        Family::C | Family::Host(_) => None,
    }
}

/// The root every counted `GObject` handle upcasts to: what a promise's box
/// holds one as (`HANDLE_BOX_GOBJECT`), since one box serves the family and
/// its release is the family's.
#[must_use]
pub fn gobject_root() -> Pointee {
    Pointee::Opaque(Handle {
        tag: "_GObject".to_owned(),
        ancestors: vec!["_GTypeInstance".to_owned()],
        family: Family::GObject,
        interface: false,
        spelling: Spelling::Tag,
    })
}

impl Pointee {
    /// Integer-valued sentinel addresses belong to uncounted data pointers.
    /// A pointer to storage may hold any element type; a function itself and
    /// an object whose family owns its lifetime require other contracts.
    #[must_use]
    pub fn admits_constant_handle(&self) -> bool {
        match self {
            Self::Opaque(handle) => handle.family == Family::C,
            Self::Const(inner) | Self::Unaligned(inner) => inner.admits_constant_handle(),
            Self::FnPointer(_) => false,
            _ => true,
        }
    }

    /// The family of the handle this is, through a `const` view.
    #[must_use]
    pub fn family(&self) -> Option<Family> {
        match self {
            Self::Opaque(handle) => Some(handle.family),
            Self::Const(inner) => inner.family(),
            _ => None,
        }
    }

    /// How a handle to this is counted: its family's answer, through a
    /// `const` view as well, since `Const<NSString>` is the same object.
    #[must_use]
    pub fn counting(&self) -> Option<Counting> {
        match self {
            Self::Opaque(handle) => handle.family.counting(),
            Self::Const(inner) => inner.counting(),
            _ => None,
        }
    }
}

impl Handle {
    /// Whether a pointer to this may be passed where one to `to` is wanted:
    /// `to`'s whole chain is a strict prefix of this one's, in one family --
    /// or `to` is a C handle nobody counts, which a counted object may be
    /// viewed as: a `GObject` is a `GTypeInstance` to C. That view holds no
    /// reference, and the ownership pass keeps the object alive across it
    /// (`own::anchors`).
    #[must_use]
    pub fn upcasts_to(&self, to: &Self) -> bool {
        if to.interface {
            // The prerequisite's chain, which this one extends: `GtkEntry`'s
            // is `GtkWidget`'s and more. Whether it implements the interface
            // is TypeScript's `__c_implements`, which is not in a handle.
            let chain: Vec<&String> = self
                .ancestors
                .iter()
                .chain(std::iter::once(&self.tag))
                .collect();
            return self.family == to.family
                && self != to
                && chain.len() >= to.ancestors.len()
                && chain
                    .iter()
                    .zip(&to.ancestors)
                    .all(|(mine, theirs)| *mine == theirs);
        }
        (self.family == to.family || to.family == Family::C)
            && self.ancestors.len() > to.ancestors.len()
            && self.ancestors.starts_with(&to.ancestors)
            && self.ancestors[to.ancestors.len()] == to.tag
    }
}

impl From<String> for Handle {
    fn from(tag: String) -> Self {
        Self {
            tag,
            ancestors: Vec::new(),
            family: Family::C,
            interface: false,
            spelling: Spelling::Tag,
        }
    }
}

impl From<&str> for Handle {
    fn from(tag: &str) -> Self {
        tag.to_owned().into()
    }
}

impl Handle {
    /// Foundation's `NSString`, which a `string` crosses an Objective-C
    /// message as.
    #[must_use]
    pub fn ns_string() -> Self {
        Self::objc("NSString")
    }

    /// The Windows Runtime's string, `HSTRING`: `struct HSTRING__ *`, a
    /// handle nothing of the program counts -- a `Copied<T>` struct's string
    /// field, made for a call or copied out of one.
    #[must_use]
    pub fn hstring() -> Self {
        Self {
            tag: "HSTRING__".to_owned(),
            ancestors: Vec::new(),
            family: Family::C,
            interface: false,
            spelling: Spelling::Tag,
        }
    }

    /// The opaque string a `StringView` lends: `const NtsBorrowedString *`, which
    /// C reads with `nts_string_view`.
    #[must_use]
    pub fn borrowed_string() -> Self {
        Self {
            tag: "NtsBorrowedString".to_owned(),
            ancestors: Vec::new(),
            family: Family::C,
            interface: false,
            spelling: Spelling::Tag,
        }
    }

    /// A Foundation class a bridge makes or reads -- `NSString`, `NSArray` --
    /// which the program only ever holds as an `NSObject`.
    #[must_use]
    pub fn objc(tag: &str) -> Self {
        Self {
            tag: tag.to_owned(),
            ancestors: vec!["NSObject".to_owned()],
            family: Family::Objc,
            interface: false,
            spelling: Spelling::Tag,
        }
    }
}

impl std::ops::Deref for Handle {
    type Target = String;
    fn deref(&self) -> &String {
        &self.tag
    }
}

impl std::fmt::Display for Handle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.tag)
    }
}

/// C storage order is declaration order, never the managed layout order.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Record {
    pub name: String,
    pub fields: Vec<Field>,
    /// Whether the members follow one another or share an address.
    ///
    /// One type for both because C has one: 6.2.5 says "structure or union
    /// type" throughout, they are declared by the same grammar, their members
    /// are reached by the same `.` and `->`, and everything here except the
    /// keyword and the offsets is common to them. Two types would have
    /// duplicated every match arm to say the same thing twice.
    pub kind: RecordKind,
    /// How this program knows the type: invented here, an authored C tag, or a
    /// record the header declares without one.
    ///
    /// **One field because two of the combinations were impossible.** These
    /// were three bools -- `foreign`, `from_header`, `anonymous` -- and
    /// `anonymous` implies `!foreign` (there is no tag) while `from_header`
    /// was only ever set alongside `foreign`. Four reachable states in eight,
    /// which is the shape that later reads as a bug. `packed` stays a bool
    /// beside this because it genuinely is independent of all three.
    pub naming: Naming,
    /// `__attribute__((packed))` -- no padding anywhere, and an alignment of 1.
    ///
    /// Declared rather than inferred, because it cannot be inferred: a packed
    /// and an unpacked declaration of the same members are the same text and
    /// different layouts. `struct epoll_event` is the case that matters --
    /// 12 bytes packed where the natural layout is 16 -- and getting it wrong
    /// puts every member of an array at the wrong address.
    pub packed: bool,
    /// A `Given<T>` pair (`c:types`): `given` says whether the member it
    /// holds was present -- `WebIDL`'s "present", its value not `undefined` --
    /// and `value` holds it. Laid out as the struct it is; what the flag
    /// changes is how the record copy writes it, computing `given` where it
    /// would otherwise have copied a member's value.
    pub given: bool,
}

/// How this program came to know a record's type.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Naming {
    /// A layout this program invented, named `NtsNative_Type{id}`. Nothing
    /// outside this program has the type, so no header can be asked about it
    /// and this compiler emits its definition.
    Invented,
    /// A C tag the declaration authored, so some header defines it and a
    /// translation unit holding that header can be asked whether this program
    /// described it correctly.
    ///
    /// `from_header` is **which** `declare module` named that header, when one
    /// did. It decides whether `program.h` includes the header or defines its
    /// own copy -- and, because it is an identity rather than a bool, which
    /// headers a program that uses this record needs. A program is not obliged
    /// to carry every header in the snapshot, and carried all of them while
    /// this said only *that* one was named.
    Tagged { from_header: Option<NodeId> },
    /// Named by a **typedef** rather than by a tag: `typedef struct { ... } X;`
    /// gives the struct no tag, only a typedef name, so C spells the type `X`
    /// and never `struct X`.
    ///
    /// Everything else about it is a header's record -- `sizeof(X)`,
    /// `offsetof(X, f)` and `_Generic(&p->f, T *)` all work -- so it is
    /// `foreign` and `from_header` like a tagged one, and differs only in the
    /// keyword that is *not* written.
    ///
    /// clang reports such a member's type as `struct X`, because an unnamed
    /// record takes a typedef name for linkage; that spelling is not one source
    /// may use, which is how this reads as a missing definition and is not one.
    Typedef { from_header: Option<NodeId> },
    /// Declared by a header **without a tag**, so nothing can name it.
    ///
    /// Inferred rather than marked: a header-defined record's members are the
    /// header's, so a member whose type carries no tag cannot be a layout this
    /// program invented. The surface says nothing about it, which is the point
    /// -- the author would have been restating what the enclosing tag says.
    ///
    /// Not called `Anonymous`, because C reserves that word for the other case:
    /// C11 6.7.2.1p13's "anonymous structure or union" is a member with **no
    /// declarator**, whose fields are reached as the enclosing record's. That
    /// is a different rule, and one word for both is how they get confused.
    ///
    /// C gives an anonymous record no spelling: no variable may be declared to
    /// point at one and `_Generic` cannot ask about one. Every consumer here
    /// reaches its members by byte offset from the enclosing record, and no
    /// definition, forward declaration or type assertion is emitted for it.
    /// `name` is still filled in, because the TypeScript side needs something
    /// to call it and a diagnostic needs something to say.
    Untagged,
}

impl Record {
    /// Whether `name` is a C tag some header defines.
    #[must_use]
    pub const fn foreign(&self) -> bool {
        matches!(self.naming, Naming::Tagged { .. } | Naming::Typedef { .. })
    }

    /// Whether C spells this type without a `struct` or `union` keyword.
    #[must_use]
    pub const fn spelled_bare(&self) -> bool {
        matches!(self.naming, Naming::Typedef { .. })
    }

    /// Whether the binding named the header that defines it, so `program.h`
    /// includes that header rather than defining its own copy.
    #[must_use]
    pub const fn from_header(&self) -> bool {
        matches!(
            self.naming,
            Naming::Tagged {
                from_header: Some(_)
            } | Naming::Typedef {
                from_header: Some(_)
            }
        )
    }

    /// The `declare module` whose `@ntsHeader` describes this record, when one
    /// does. What a program needs in its translation unit is the union of these
    /// over the records and calls it actually holds.
    #[must_use]
    pub const fn declaring_module(&self) -> Option<NodeId> {
        match self.naming {
            Naming::Tagged { from_header } | Naming::Typedef { from_header } => from_header,
            _ => None,
        }
    }

    /// Whether the header declares it without a tag. See [`Naming::Untagged`].
    #[must_use]
    pub const fn untagged(&self) -> bool {
        matches!(self.naming, Naming::Untagged)
    }
}

/// Whether a record's members follow one another or share an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RecordKind {
    Struct,
    Union,
}

impl RecordKind {
    /// The C keyword, which is also half of the type's spelling: a tag lives in
    /// one namespace but `struct x` and `union x` are different type names.
    #[must_use]
    pub const fn keyword(self) -> &'static str {
        match self {
            Self::Struct => "struct",
            Self::Union => "union",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Field {
    pub name: String,
    pub ty: Pointee,
}

impl Pointee {
    /// [`Self::holds_counted`], but only handles whose family does not keep its
    /// objects alive by scanning the stack (`Family::stack_rooted`): a host's
    /// object in a by-value argument is on the stack for the call, as the
    /// argument is, and the host's conservative scan finds it there.
    #[must_use]
    pub fn holds_counted_off_the_stack(&self) -> bool {
        match self {
            Self::Pointer(pointee) => {
                pointee.counting().is_some() && !pointee.family().is_some_and(Family::stack_rooted)
            }
            Self::Record(record) => record
                .fields
                .iter()
                .any(|field| field.ty.holds_counted_off_the_stack()),
            Self::Array { element, .. } | Self::Flexible(element) | Self::Const(element) => {
                element.holds_counted_off_the_stack()
            }
            _ => false,
        }
    }

    /// Whether storage of this type holds a handle the program counts,
    /// directly or in a nested record or array.
    #[must_use]
    pub fn holds_counted(&self) -> bool {
        match self {
            Self::Pointer(pointee) => pointee.counting().is_some(),
            Self::Record(record) => record.fields.iter().any(|field| field.ty.holds_counted()),
            Self::Array { element, .. } | Self::Flexible(element) | Self::Const(element) => {
                element.holds_counted()
            }
            _ => false,
        }
    }

    #[must_use]
    pub fn c_type(&self) -> String {
        match self {
            Self::Opaque(handle) => match handle.spelling {
                Spelling::Tag => format!("struct {}", handle.tag),
                Spelling::Typedef => handle.tag.clone(),
            },
            Self::Scalar(scalar) => scalar.c_type().to_owned(),
            // The width belongs to the *declarator*, not the type: C writes
            // `unsigned int ihl : 4`, so `c_type` is the storage unit and
            // whoever emits the member appends the `: width`.
            Self::Bits { unit, .. } => unit.c_type().to_owned(),
            // `char` for an anonymous one, which is not a description of it: C
            // has no spelling for a record the header left untagged, and
            // `char *` is the type any address may be held as. Every access
            // through it is byte arithmetic from the enclosing record, which
            // is what a C programmer writes when they cannot name a type
            // either. A member *declaration* of one would be wrong, and
            // `types` refuses to emit a record that holds one.
            Self::Record(layout) if layout.untagged() => "char".to_owned(),
            // A typedef-named record is spelled bare: `__sigset_t`, never
            // `struct __sigset_t`, because the struct has no tag to write.
            Self::Record(layout) if layout.spelled_bare() => layout.name.clone(),
            Self::Record(layout) => format!("{} {}", layout.kind.keyword(), layout.name),
            Self::Pointer(pointee) => pointee.pointer_type(),
            Self::Void => "void".to_owned(),
            // A const *pointer* takes the qualifier after its star --
            // `char * const` -- because `const char *` is a pointer to a const
            // `char`, a different type. Written before first, a
            // `const char * const *` came out `const const char * *`.
            Self::Const(pointee) if matches!(**pointee, Self::Pointer(_)) => {
                format!("{} const", pointee.c_type())
            }
            Self::Const(pointee) => format!("const {}", pointee.c_type()),
            // The element's spelling. C writes the length in the *declarator*
            // -- `char name[65]`, not `char[65] name` -- so a member emits it
            // beside the name and a bare type spelling cannot carry it.
            // An array's bound and a flexible array's brackets both live in
            // the *declarator*, after the name, so neither is part of the type
            // spelling and both answer with the element.
            Self::Array { element, .. } | Self::Flexible(element) => element.c_type(),
            // A typedef, because C has no inline spelling for this. The name is
            // derived from the element so that two of them agree and two
            // different ones cannot collide -- the same rule the function
            // pointer typedefs follow, for the same reason.
            Self::Unaligned(pointee) => pointee.unaligned_typedef(),
            // A bare function type has no spelling here and should not be
            // reached: every use is `Pointer(FnPointer)`, whose `c_type` is
            // this one's `pointer_type` and therefore the typedef.
            Self::FnPointer(signature) => signature.name.clone(),
        }
    }

    /// Whether a `Self *` may become a `to *` with no cast, as C does at a call.
    ///
    /// C performs exactly two implicit pointer conversions and this is both of
    /// them: any object pointer to `void *`, and adding qualification. They
    /// compose -- `uint8_t *` reaches `const void *` -- which is why this
    /// recurses rather than listing pairs.
    ///
    /// One direction only. Dropping `const`, or turning a `void *` back into a
    /// typed pointer, are the conversions mistakes are made of, and C requires a
    /// cast for both. TypeScript refuses them too, `ConstPtr<T>` not satisfying
    /// `Ptr<T>`; this is the second of two guards rather than the only one.
    ///
    /// **And one conversion C does not do, which a class hierarchy does.** A
    /// `GtkButton *` is a `GtkWidget *` because `GObject` lays every instance out
    /// with its parent's instance struct first -- the conversion C spells
    /// `GTK_WIDGET(button)`. Only upward, and only along the chain the handle
    /// was declared with: a downcast is a runtime question
    /// (`g_type_check_instance_is_a`), and `widget as GtkButton` typechecks in
    /// TypeScript because the two overlap, so this is where it is refused.
    #[must_use]
    pub fn converts_to(&self, to: &Self) -> bool {
        match to {
            Self::Void => true,
            Self::Const(inner) => self == &**inner || self.converts_to(inner),
            Self::Opaque(to) => matches!(self, Self::Opaque(from) if from.upcasts_to(to)),
            _ => false,
        }
    }

    /// `T *`, with C's one irregularity absorbed.
    ///
    /// A pointer to a function is `int (*)(int)`, which cannot be written as a
    /// spelling followed by a `*` -- the declarator wraps the name. The typedef
    /// is that whole thing, so this answers with the typedef and adds nothing.
    #[must_use]
    pub fn pointer_type(&self) -> String {
        match self {
            Self::FnPointer(signature) => signature.name.clone(),
            other => format!("{} *", other.c_type()),
        }
    }

    /// The typedef name for this pointee read without alignment.
    ///
    /// A C identifier derived from the spelling: `unsigned int` becomes
    /// `__nts_unaligned_unsigned_int`, and the substitution is the same one the
    /// function-pointer typedefs use so that one shape is always one name.
    #[must_use]
    pub fn unaligned_typedef(&self) -> String {
        let mut name = String::from("__nts_unaligned_");
        for byte in self.c_type().bytes() {
            match byte {
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => name.push(byte as char),
                b'*' => name.push('p'),
                _ => name.push('_'),
            }
        }
        name
    }

    /// `typedef unsigned int __nts_unaligned_unsigned_int __attribute__((aligned(1)));`
    ///
    /// Not ISO C. There is no ISO way to say this: reducing a type's alignment
    /// is an extension, which clang and gcc both have, and a program describing
    /// a packed struct is already outside ISO by the time it gets here.
    #[must_use]
    pub fn unaligned_definition(&self) -> String {
        format!(
            "typedef {} {} __attribute__((aligned(1)));",
            self.c_type(),
            self.unaligned_typedef()
        )
    }

    /// The pointee underneath any view -- const, unaligned, or both.
    #[must_use]
    pub fn viewed(&self) -> &Self {
        match self {
            Self::Const(inner) | Self::Unaligned(inner) => inner.viewed(),
            other => other,
        }
    }

    /// `element_type`, as the slot C reads on `abi` rather than the value
    /// HIR holds. They differ only where `Scalar::abi` does.
    #[must_use]
    pub fn abi_element_type(&self, abi: NativeAbi) -> Option<HirType> {
        match self {
            Self::Scalar(scalar) => Some(scalar.abi(abi)),
            Self::Bits { unit, .. } => Some(unit.abi(abi)),
            Self::Const(inner) | Self::Unaligned(inner) => inner.abi_element_type(abi),
            other => other.element_type(),
        }
    }

    /// A loadable scalar or pointer slot. Aggregates are addressable, but a
    /// whole-aggregate load/copy is not an implicit pointer assignment.
    #[must_use]
    pub fn element_type(&self) -> Option<HirType> {
        match self {
            Self::Scalar(scalar) => Some(scalar.representation()),
            // Loadable as a value and only as a value. A bit-field has no
            // address, so nothing may point at one -- which is why the surface
            // projects it without the phantom `addrOf` reads.
            Self::Bits { unit, .. } => Some(unit.representation()),
            // Reading `p.name[i]` is reading a `T`, exactly as for a sized
            // array: the decay is the same and only the extent is missing. It
            // answered with a *pointer* first, which is the type
            Self::Pointer(pointee) => Some(HirType::NativePointer((**pointee).clone())),
            // A view loads exactly what the type underneath it does, which is
            // what C allows through both of these. What they restrict is
            // elsewhere: a `const` view must not *store*, and that is refused
            // where stores are lowered rather than by pretending the element
            // does not exist; an unaligned one changes how a backend spells
            // the access and not what is found there.
            Self::Const(pointee) | Self::Unaligned(pointee) => pointee.element_type(),
            // Reading `p.name[i]` is reading a `T`: the array decays to a
            // pointer to its first element, exactly as it does in C.
            // Reading `p.name[i]` is reading a `T` for both: the array decays
            // to a pointer to its first element, exactly as in C, and a
            // flexible member decays the same way with no extent to state.
            //
            // A flexible one answered with a *pointer* first, which is the type
            // `native.index.addr` produces rather than the type it loads. The
            // verifier said so: "native memory element", expected a pointer,
            // found one.
            Self::Array { element, .. } | Self::Flexible(element) => element.element_type(),
            // Nothing here is a value this can load, for four different
            // reasons that come to one answer.
            //
            // `void` has no element and no size to step by, which is what
            // keeps a `void *` an address to hand onward rather than storage
            // this program may read through. An opaque tag and a record are
            // storage whose *address* is the thing -- reading a record as a
            // value would be an aggregate copy, which `copy` is for. And a
            // function is not a value at all: `Pointer(FnPointer)` is the
            // loadable thing, and the pointer arm above answers for it with
            // `NativePointer(FnPointer)`, one word holding a function's
            // address, which is what `p.run` reads and what a bridge produces.
            Self::FnPointer(_) | Self::Opaque(_) | Self::Record(_) | Self::Void => None,
        }
    }
}

impl std::fmt::Display for Pointee {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Opaque(name) => write!(f, "{name}"),
            Self::Scalar(scalar) => write!(f, "{}", scalar.c_type()),
            Self::Bits { unit, width } => write!(f, "{}:{width}", unit.c_type()),
            Self::Flexible(element) => write!(f, "{element}[]"),
            Self::Record(layout) => write!(f, "{}", layout.name),
            Self::Pointer(pointee) => write!(f, "{pointee}*"),
            Self::Void => write!(f, "void"),
            Self::Const(pointee) => write!(f, "const {pointee}"),
            Self::Array { element, length } => write!(f, "{element}[{length}]"),
            Self::Unaligned(pointee) => write!(f, "unaligned {pointee}"),
            Self::FnPointer(signature) => write!(f, "{}", signature.name),
        }
    }
}

impl Type {
    /// A closure's synthesized layout differs from its callable interface.
    /// Both cross this convention as a header pointer; preserve the actual
    /// layout on the operand so reachability and ownership can still see it.
    #[must_use]
    pub fn accepts(&self, actual: &HirType) -> bool {
        matches!(
            (self, actual),
            (
                Self::Managed(ManagedType::Object(_)),
                HirType::Managed(ManagedType::Object(_))
            )
        ) || self.representation() == *actual
    }

    /// The slot C passes this in on `abi`, where `representation` is the
    /// value HIR holds. They differ only where `Scalar::abi` does.
    #[must_use]
    pub fn abi(&self, abi: NativeAbi) -> HirType {
        match self {
            Self::Scalar(scalar) => scalar.abi(abi),
            other => other.representation(),
        }
    }

    #[must_use]
    pub fn representation(&self) -> HirType {
        match self {
            Self::Pointer(name) => HirType::NativePointer(name.clone()),
            Self::Scalar(scalar) => scalar.representation(),
            Self::Bool => HirType::Bool,
            Self::Void => HirType::Void,
            Self::Managed(ty) => HirType::Managed(ty.clone()),
            Self::Erased => HirType::Erased,
            Self::BigInt => HirType::BigInt,
            // The function pointer itself, not a `void *` standing in for one.
            //
            // It was `Pointee::Void` on the reasoning that this is one machine
            // word holding an address the program never reads through -- true,
            // and it made the emitted C say things ISO C does not: assigning a
            // function to a `void *`, and passing a `void *` where an
            // `__nts_cfn_int_int` is wanted. `-pedantic-errors` reported ten of
            // those in `native-callback`. POSIX does guarantee the
            // representation, which is why it worked; the declaration was
            // simply less true than it could be.
            //
            // Saying the real thing also removes a conversion: the specializer
            // converts each argument to its parameter's representation, and
            // with `void *` that inserted `v4 = (void *)v2;` before every call.
            Self::FnPointer(signature) => {
                HirType::NativePointer(Pointee::FnPointer(signature.clone()))
            }
            Self::Record(record) => HirType::NativePointer(Pointee::Record(record.clone())),
        }
    }

    #[must_use]
    pub fn c_type(&self) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::Borrowed(match self {
            Self::Pointer(pointee) => return std::borrow::Cow::Owned(pointee.pointer_type()),
            Self::Scalar(scalar) => scalar.c_type(),
            Self::Bool => "bool",
            Self::Void => "void",
            Self::Erased => "NtsValue",
            Self::BigInt => "__int128",
            // The typedef's name. A function pointer's C spelling wraps the
            // declarator around the name, so it cannot be written where a type
            // precedes a name; every use goes through the typedef instead.
            Self::FnPointer(signature) => return std::borrow::Cow::Borrowed(&signature.name),
            Self::Record(record) => {
                return std::borrow::Cow::Owned(Pointee::Record(record.clone()).c_type());
            }
            Self::Managed(ty) => match ty {
                ManagedType::BoxedBigInt => "NtsBigIntBox *",
                ManagedType::String => "NtsString *",
                // A region's handle is a box, read as nothing but a header.
                ManagedType::Object(_) | ManagedType::Identity | ManagedType::Region => {
                    "NtsHeader *"
                }
                ManagedType::Array(_) => "NtsArray *",
                ManagedType::Template => "const NtsArray *",
                ManagedType::Promise(_) => "NtsPromise *",
                ManagedType::Map(..) | ManagedType::Table(..) | ManagedType::Set(_) => "NtsMap *",
                ManagedType::Date => "NtsDate *",
                ManagedType::RegExp => "NtsRegExp *",
                ManagedType::Buffer => "NtsBuffer *",
                ManagedType::View(_) | ManagedType::AnyView | ManagedType::DataView => "NtsView *",
                ManagedType::Symbol => "NtsSymbol *",
            },
        })
    }
}

/// A C ABI type read from a TypeScript type, for the plain (unmanaged) case.
///
/// Hoisted out of `Function::from_signature` so the struct schema can ask the
/// same question about a *member*: a function-typed member is a C function
/// pointer for exactly the reason a function-typed parameter is, and two
/// answers to that would be two places to keep in agreement.
pub(crate) fn abi_type(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<Type> {
    abi_type_within(snapshot, ty, &mut TypePath::default())
}

fn abi_type_within(
    snapshot: &SemanticSnapshot,
    ty: TypeId,
    visiting: &mut TypePath,
) -> Option<Type> {
    visiting.within(ty, |visiting| abi_type_body(snapshot, ty, visiting))
}

fn abi_type_body(snapshot: &SemanticSnapshot, ty: TypeId, visiting: &mut TypePath) -> Option<Type> {
    if let Some(scalar) = int_bool(snapshot, ty) {
        return Some(Type::Scalar(scalar));
    }
    if let Some(record) = schema::by_value(snapshot, ty) {
        return Some(Type::Record(record));
    }
    if let Some(name) = pointer(snapshot, ty) {
        return Some(Type::Pointer(name));
    }
    if let Some(scalar) = scalar(snapshot, ty) {
        return Some(Type::Scalar(scalar));
    }
    match &snapshot.types.get(ty.0 as usize)?.kind {
        TypeKind::Boolean => Some(Type::Bool),
        TypeKind::Void => Some(Type::Void),
        // A type parameter is what its constraint is: the polymorphic `this`
        // of a method, whose constraint is the class -- `this.emit(...)`
        // inside a GObject subclass passes the instance as the handle it is.
        TypeKind::TypeParameter {
            constraint: Some(constraint),
            ..
        } => abi_type_within(snapshot, *constraint, visiting),
        // `F | null`: the same function pointer, which C passes as NULL
        // when the program passes `null`. A null pointer and a valid one
        // share a representation, as they do for `Ptr<T> | null`.
        //
        // **`| null` is the API's claim, not a safety net.** It says the
        // C function documents NULL as meaningful there -- `SetTimer`
        // posting `WM_TIMER` instead of calling back -- and nothing here
        // can check that. A function that calls a NULL callback anyway
        // crashes, and that is its contract, not this binding's.
        TypeKind::Union(parts) => {
            let [a, b] = parts.as_slice() else {
                return None;
            };
            let is_null = |id: &TypeId| {
                matches!(
                    snapshot.types.get(id.0 as usize).map(|t| &t.kind),
                    Some(TypeKind::Null)
                )
            };
            let payload = if is_null(a) {
                b
            } else if is_null(b) {
                a
            } else {
                return None;
            };
            match abi_type_within(snapshot, *payload, visiting)? {
                function @ Type::FnPointer(_) => Some(function),
                _ => None,
            }
        }
        // An ordinary TypeScript function type, which at a C ABI
        // boundary can mean one thing: a function pointer. No wrapper
        // type is invented to say so, because there is nothing else it
        // could have meant and a second spelling would be a second
        // fact to keep in agreement.
        //
        // Every parameter and the result go through this same function,
        // so a callback taking a `Ptr<T>` or returning `c_int` is
        // described by the rules already in use, and one that takes
        // something with no C ABI is refused here rather than at the
        // point where it would have been emitted.
        TypeKind::Function(id) => {
            let signature = snapshot.signatures.get(id.0 as usize)?;
            let (parameters, _) = callback_slots_within(snapshot, signature, visiting)?;
            let result = abi_type_within(snapshot, signature.return_type, visiting)?;
            // A callback taking or returning a record by value would need
            // its bridge to do what a call does here; nothing does yet.
            if parameters
                .iter()
                .chain([&result])
                .any(|ty| matches!(ty, Type::Record(_)))
            {
                return None;
            }
            Some(Type::FnPointer(std::sync::Arc::new(FnPointer::spell(
                parameters, result,
            ))))
        }
        _ => None,
    }
}

/// Whether a callback bridge's argument is a string C lends: the
/// `const char *` a `string` parameter is in the callback's C signature
/// ([`abi_type`]), where the compiled function takes a string. Both backends'
/// bridges ask this, and copy the string in for the call.
///
/// Its sibling [`lent_ns_string`] must agree about *when*: both copy after
/// `nts_callback_enter` and release after the call, before
/// `nts_callback_leave`. The compiled function borrows the copy, and a
/// store of it takes its own count (`own::Summaries::consumes` leaves
/// every entered and dispatched function out), so a string kept past the
/// call outlives the release.
#[must_use]
pub fn lent_string(foreign: &Type, compiled: &super::HirType) -> bool {
    *foreign == Encoding::Utf8.c_type()
        && matches!(
            compiled,
            super::HirType::Managed(super::ManagedType::String)
        )
}

/// The C type of a callback's `string` result: `char *`, which C owns.
#[must_use]
pub fn owned_c_string() -> Type {
    Type::Pointer(Pointee::Scalar(Scalar::Char))
}

/// Whether a callback bridge's result is a string C takes over: the `char *`
/// a `string` result is in a closure's C signature (`callback_signature`), where
/// the compiled function answers a string. Both backends' bridges ask this,
/// and answer a `malloc`ed copy (`nts_string_to_owned_cstring`), releasing
/// the string the function answered.
///
/// Owned, and never lent, because a result outlives the call that made it:
/// there is no point after which a lent one could be given back. `GLib`'s
/// callbacks agree -- the generic marshaller `g_value_take_string`s what a
/// `GtkClosureExpression`'s function answers, and `GtkScaleFormatValueFunc`'s
/// result is transfer-full -- and the binder refuses a string result that is
/// not.
#[must_use]
pub fn owned_string(foreign: &Type, compiled: &super::HirType) -> bool {
    *foreign == owned_c_string()
        && matches!(
            compiled,
            super::HirType::Managed(super::ManagedType::String)
        )
}

/// Whether an Objective-C entry point's argument is an `NSString` the runtime
/// lends: the `NSString *` a `string` parameter is in the method's C
/// signature ([`imp_signature`]), where the compiled method takes a string.
/// Both backends' entry points ask this, and copy the text in for the call,
/// as Swift's `String` parameter of an `@objc` method is bridged -- inside
/// the same `nts_callback_enter`/`nts_callback_leave` bracket as
/// [`lent_string`]'s copy, released after the call as that one is.
/// macos-classes' `kept` line keeps one past the call and reads it after.
/// With the ownership exclusion disabled it read `yz yz`: freed and reused.
#[must_use]
pub fn lent_ns_string(foreign: &Type, compiled: &super::HirType) -> bool {
    matches!(foreign, Type::Pointer(Pointee::Opaque(handle)) if *handle == Handle::ns_string())
        && matches!(
            compiled,
            super::HirType::Managed(super::ManagedType::String)
        )
}

/// Whether an Objective-C entry point answers an `NSString` made of the
/// compiled method's string: the `NSString *` a `string` result is in the
/// method's C signature ([`imp_signature`]). Both backends' entry points ask
/// this, make the object inside the call's bracket, give the program's string
/// back, and answer the object at +0 as a getter's result is under ARC --
/// autoreleased where the program counts.
#[must_use]
pub fn answered_ns_string(foreign: &Type, compiled: &super::HirType) -> bool {
    lent_ns_string(foreign, compiled)
}

/// A callback's C parameters, read from its TypeScript signature, and what
/// its bridge converts among them (`Bridging`): the one derivation of both,
/// so the C signature and the bridge cannot disagree about which argument
/// is which.
///
/// - A rest parameter of a fixed tuple is its elements, which is what
///   TypeScript means by it: `(self: S, ...args: [by: number])` is a handler
///   taking `self` and a `double`, the shape a signal map (`WithSignals`)
///   instantiates to. A rest of an array has no fixed arity for C to call
///   with, and stays refused.
/// - A `string` C passes a callback, lent for the call: its `const char *`,
///   which the bridge copies into a string and gives back after. A `string`
///   a callback *returns* has an owner nothing here can name, and stays
///   refused.
/// - A boxed record: C's pointer to it, which the bridge boxes.
/// - An array of objects (`CHandles`, `Counted`): C's array and its length,
///   two C parameters, which the bridge makes one array of.
fn callback_slots(
    snapshot: &SemanticSnapshot,
    signature: &nts_semantic_schema::SignatureRecord,
) -> Option<(Vec<Type>, super::Bridging)> {
    callback_slots_within(snapshot, signature, &mut TypePath::default())
}

fn callback_slots_within(
    snapshot: &SemanticSnapshot,
    signature: &nts_semantic_schema::SignatureRecord,
    visiting: &mut TypePath,
) -> Option<(Vec<Type>, super::Bridging)> {
    let mut parameters = Vec::with_capacity(signature.parameters.len());
    let mut bridging = super::Bridging::default();
    let mut one =
        |parameters: &mut Vec<Type>, bridging: &mut super::Bridging, ty: TypeId| -> Option<()> {
            let at = u32::try_from(parameters.len()).ok()?;
            if is_c_string(snapshot, ty) {
                parameters.push(Encoding::Utf8.c_type());
            } else if let Some(array) =
                native_array(snapshot, ty).filter(|array| array.role == Role::Handles)
            {
                let slots =
                    array_slots(snapshot, "a callback", "an array", &array, parameters.len())
                        .ok()?;
                let (mut elements, mut length) = (None, None);
                for (offset, (c, role)) in slots.into_iter().enumerate() {
                    let slot = at + u32::try_from(offset).ok()?;
                    match role {
                        Role::Handles => elements = Some(slot),
                        Role::Length { .. } => length = Some(slot),
                        _ => return None,
                    }
                    parameters.push(c);
                }
                // Only a counted one: C says how long by nothing else.
                bridging.arrays.push(super::HandleArrayParameter {
                    at: elements?,
                    length_at: length?,
                });
            } else {
                if let Some(record) = schema::boxed(snapshot, ty) {
                    bridging.boxed.push(super::BoxedParameter {
                        at,
                        get_type: record.get_type,
                    });
                }
                parameters.push(abi_type_within(snapshot, ty, visiting)?);
            }
            Some(())
        };
    for parameter in &signature.parameters {
        match &snapshot.types.get(parameter.ty.0 as usize)?.kind {
            TypeKind::Tuple(elements) if parameter.rest => {
                for element in &elements.elements {
                    one(&mut parameters, &mut bridging, *element)?;
                }
            }
            _ if parameter.rest => return None,
            TypeKind::NonPrimitive | TypeKind::UniqueSymbol => {
                one(&mut parameters, &mut bridging, parameter.ty)?;
            }
            _ => one(&mut parameters, &mut bridging, parameter.ty)?,
        }
    }
    Some((parameters, bridging))
}

/// `string` or `string | null`: what a callback's bridge reads from a lent
/// `const char *` (NULL as `null`), or answers as an owned `char *`.
fn is_c_string(snapshot: &SemanticSnapshot, ty: TypeId) -> bool {
    let kind = |ty: &TypeId| snapshot.types.get(ty.0 as usize).map(|record| &record.kind);
    match kind(&ty) {
        Some(TypeKind::String) => true,
        Some(TypeKind::Union(parts)) => {
            parts
                .iter()
                .any(|part| matches!(kind(part), Some(TypeKind::String)))
                && parts
                    .iter()
                    .all(|part| matches!(kind(part), Some(TypeKind::String | TypeKind::Null)))
        }
        _ => false,
    }
}

/// A C function pointer read from an ordinary TypeScript function type.
///
/// `None` for anything else, including a function whose signature names
/// something with no C ABI -- refused here rather than where it would have
/// been emitted.
#[must_use]
pub fn fn_pointer(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<std::sync::Arc<FnPointer>> {
    match abi_type(snapshot, ty)? {
        Type::FnPointer(signature) => Some(signature),
        _ => None,
    }
}

impl Function {
    /// Whether a record crosses this call by value, as an argument or as the
    /// result. A backend that has no aggregate calling convention asks this
    /// and refuses by name, because a record's HIR representation is a pointer
    /// and would otherwise pass every check a pointer passes.
    #[must_use]
    pub fn passes_a_record(&self) -> bool {
        self.parameters
            .iter()
            .chain([&self.result])
            .any(|ty| matches!(ty, Type::Record(_)))
    }

    /// The storage a record result is written into, when there is one: the
    /// call's argument after every declared parameter (see [`Type::Record`]).
    /// Never alongside a variadic tail, which `from_signature` refuses.
    #[must_use]
    pub fn destination(&self) -> Option<&Type> {
        matches!(self.result, Type::Record(_)).then_some(&self.result)
    }

    /// What an HIR call to this carries, in order: the declared parameters,
    /// then the destination. The variadic tail is not in it.
    pub fn argument_types(&self) -> impl Iterator<Item = &Type> {
        self.parameters.iter().chain(self.destination())
    }

    /// The type of an HIR call's argument `at`: a declared parameter, the
    /// destination, or past both the variadic tail.
    #[must_use]
    pub fn argument(&self, at: usize) -> Option<&Type> {
        self.argument_types().nth(at).or(self.variadic.as_ref())
    }

    /// The type of the call's own value: the result, except for a record,
    /// which the call writes into its destination and does not produce.
    #[must_use]
    pub fn call_result(&self) -> HirType {
        if self.destination().is_some() {
            HirType::Void
        } else {
            self.result.representation()
        }
    }

    /// Aliases such as `int`/`int32_t` agree on the supported LP64 targets;
    /// signedness remains part of the contract even where LLVM erases it.
    #[must_use]
    pub fn same_abi(&self, other: &Self) -> bool {
        self.result.same_abi(&other.result)
            && self.parameters.len() == other.parameters.len()
            && self
                .parameters
                .iter()
                .zip(&other.parameters)
                .all(|(a, b)| a.same_abi(b))
    }

    /// `throws` is `@ntsThrows`: the parameter that is the error slot, and the
    /// function that turns an error into its message. `defaults` is
    /// `@ntsDefault`, read by [`parse_defaults`]. The Windows Runtime's two:
    /// `@ntsHresult`'s shape, and `@ntsReference`'s parameters, read by
    /// [`parse_references`].
    #[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
    pub fn from_signature(
        snapshot: &SemanticSnapshot,
        name: String,
        signature: &nts_semantic_schema::SignatureRecord,
        abi: Option<&str>,
        throws: Option<(&str, &str)>,
        defaults: &[(String, ParameterDefault)],
        (hresult, references): (Option<Hresult>, &[Reference]),
    ) -> Result<Self, String> {
        let abi_type = |ty| {
            if abi == Some("managed") {
                managed_abi_type(snapshot, ty)
            } else {
                abi_type(snapshot, ty)
            }
        };
        if let Some(abi) = abi
            && abi != "managed"
        {
            return Err(format!(
                "foreign function `{name}` with unknown @ntsAbi `{abi}`"
            ));
        }
        // Not `async`: a foreign function is an ambient declaration, and
        // TypeScript rejects the modifier there outright (TS1040), so the case
        // this once claimed to refuse cannot be written.
        if !signature.type_parameters.is_empty() || signature.is_construct {
            return Err(format!(
                "foreign function `{name}` with a generic or constructor signature"
            ));
        }
        let mut parameters = Vec::with_capacity(signature.parameters.len());
        let mut roles = Vec::with_capacity(signature.parameters.len());
        let mut variadic = None;
        tags_name_parameters(&name, signature, throws, defaults)?;
        let (mut given, mut consumes) = (Vec::new(), Vec::new());
        for (at, parameter) in signature.parameters.iter().enumerate() {
            // The error slot, the one parameter a caller may leave out: C
            // reports through it, and the compiler supplies one when omitted.
            if let Some((slot, converter)) = throws
                && parameter.name == slot
            {
                let (ty, role) = error_slot(snapshot, &name, parameter, converter)?;
                parameters.push(ty);
                roles.push(role);
                continue;
            }
            if parameter.optional {
                let Some((_, value)) = defaults.iter().find(|(named, _)| *named == parameter.name)
                else {
                    return Err(format!(
                        "foreign function `{name}` with an optional parameter `{}` that no @ntsDefault gives a value",
                        parameter.name
                    ));
                };
                given.push((parameters.len(), *value));
                parameters.push(defaulted(snapshot, &name, parameter, *value)?);
                roles.push(Role::Plain);
                continue;
            }
            if parameter.rest {
                let element = rest_element(snapshot, &name, parameter, at, signature)?;
                let ty = abi_type(element)
                    .filter(|ty| *ty != Type::Void)
                    .ok_or_else(|| format!(
                        "foreign function `{name}` variadic tail `{}` without a native ABI element type",
                        parameter.name
                    ))?;
                variadic_tail_is_passable(&name, &ty, parameters.is_empty())?;
                variadic = Some(ty);
                continue;
            }
            if abi.is_none()
                && let Some(slots) =
                    c_parameter(snapshot, &name, parameter, (parameters.len(), references))?
            {
                for (ty, role) in slots {
                    parameters.push(ty);
                    roles.push(role);
                }
                continue;
            }
            let ty = abi_type(parameter.ty)
                .filter(|ty| *ty != Type::Void)
                .ok_or_else(|| no_abi_type(snapshot, parameter.ty, &name, Some(&parameter.name)))?;
            if consumed(snapshot, &name, parameter, &ty)? {
                consumes.push(parameters.len());
            }
            parameters.push(ty);
            roles.push(Role::Plain);
        }
        let returned = if let Some(shape) = hresult {
            hresult_result(
                snapshot,
                &name,
                signature.return_type,
                abi,
                shape,
                (&mut parameters, &mut roles),
            )?
        } else {
            returned(snapshot, &name, signature.return_type, abi)?
        };
        let result = records_checked(&name, &parameters, variadic.is_some(), returned.result)?;
        let result_as_number = matches!(&result, Type::Scalar(kind) if kind.needs_exact_integer())
            && !over_bigint(snapshot, signature.return_type);
        Ok(Self {
            thunk: None,
            name,
            convention: if abi == Some("managed") {
                Convention::Nts
            } else {
                Convention::C
            },
            retention: by_value_retention(retention_of(&roles), &parameters, &result),
            parameters,
            variadic,
            result,
            // Filled in by whoever resolved the callee, which is the only place
            // that has the declaration node.
            declared_at: None,
            roles,
            returns_string: returned.string,
            returns_array: returned.array,
            returns_dictionary: returned.dictionary,
            returns_set: returned.set,
            send: None,
            returns_owned: returned.owned,
            consumes,
            frameworks: Vec::new(),
            libraries: Vec::new(),
            defaults: given,
            result_as: returned.program,
            result_as_number,
            vtable: None,
            hresult: hresult.is_some(),
        })
    }
}

/// What the callee keeps of each parameter, as far as the declaration says.
///
/// A scoped closure is called only during the call and its context is released
/// after it: nothing of either outlives the call, which is `NotRetained` stated
/// by the type rather than by a tag. Everything else starts `Unknown`, and an
/// `@ntsNoEscape` may narrow it where the callee is resolved.
/// A record passed by value is copied by C, so the storage the argument points
/// at is read and not kept. A record result is written through one more
/// argument, past the declared ones, into storage the callee never sees as an
/// address. Both are borrows, which is what lets a `NativeLocal` be either.
fn by_value_retention(
    mut retention: Vec<Retention>,
    parameters: &[Type],
    result: &Type,
) -> Vec<Retention> {
    for (at, ty) in parameters.iter().enumerate() {
        if matches!(ty, Type::Record(_))
            && let Some(slot) = retention.get_mut(at)
        {
            *slot = Retention::NotRetained;
        }
    }
    if matches!(result, Type::Record(_)) {
        retention.resize(parameters.len(), Retention::Unknown);
        retention.push(Retention::NotRetained);
    }
    retention
}

/// `result`, once every record the signature passes or returns by value has
/// been checked, along with the one shape a record result's destination cannot
/// share: a variadic tail, which would put it after arguments whose count only
/// the call knows.
fn records_checked(
    name: &str,
    parameters: &[Type],
    variadic: bool,
    result: Type,
) -> Result<Type, String> {
    for ty in parameters {
        if let Type::Record(record) = ty {
            by_value_record_is_passable(name, record, Direction::Lent)?;
        }
    }
    if let Type::Record(record) = &result {
        by_value_record_is_passable(name, record, Direction::Returned)?;
    }
    if variadic && matches!(result, Type::Record(_)) {
        return Err(format!(
            "foreign function `{name}` is variadic and returns a record by value"
        ));
    }
    Ok(result)
}

/// Which way a by-value record crosses, which decides whether a counted handle
/// inside it may.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Direction {
    /// An argument: C has a copy for the call's duration, on the stack, so a
    /// host's handle member is lent as a host's handle argument is -- not
    /// retained into the copy, not released from it -- and the host's
    /// conservative stack scan keeps it alive. Any other counted family still
    /// refuses: reference counting would release an owned one at its last use,
    /// which is the store into the copy, before the call reads it.
    Lent,
    /// A result: C hands a handle back inside it, and whose reference that is
    /// is a question no record answers.
    Returned,
}

/// What a record must be to cross by value.
///
/// - **No counted handle inside a result.** One handed back inside a copy is an
///   ownership edge no record says the direction of, which is `classify`'s
///   question and a different feature. ARC agrees: a struct with a `__strong`
///   member is a non-trivial C struct. An *argument* lends a host's handle
///   members for the call, as a host's handle argument does:
///   `MouseEventInit.relatedTarget`. See [`Direction::Lent`].
/// - **A C spelling.** An untagged record has none, so neither the prototype
///   nor the cast can name it.
/// - **Not packed and no flexible member.** A packed record's registers are
///   not what its members suggest, and a flexible member has no extent to
///   copy.
fn by_value_record_is_passable(
    name: &str,
    record: &Record,
    direction: Direction,
) -> Result<(), String> {
    let refuse = |why: &str| {
        Err(format!(
            "foreign function `{name}` passes `{}` by value, which {why}",
            record.name
        ))
    };
    if record.untagged() {
        return refuse("C has no name for");
    }
    if record.packed {
        return refuse("is packed; take it by pointer");
    }
    let counted = |field: &&Field| match direction {
        Direction::Returned => field.ty.holds_counted(),
        Direction::Lent => field.ty.holds_counted_off_the_stack(),
    };
    if let Some(field) = record.fields.iter().find(counted) {
        return Err(format!(
            "foreign function `{name}` passes `{}` by value, and its member `{}` is a counted handle: a copy would be a second owner",
            record.name, field.name
        ));
    }
    if record
        .fields
        .iter()
        .any(|field| matches!(field.ty, Pointee::Flexible(_)))
    {
        return refuse("ends in a flexible array member with no extent to copy");
    }
    Ok(())
}

fn retention_of(roles: &[Role]) -> Vec<Retention> {
    roles
        .iter()
        .scan(false, |scoped, role| {
            Some(match role {
                Role::Closure {
                    lifetime: Lifetime::Call,
                    ..
                } => {
                    *scoped = true;
                    Retention::NotRetained
                }
                Role::ClosureData if *scoped => Retention::NotRetained,
                // C writes the result there during the call, and the slot is
                // the caller's local, read once it returns.
                Role::Result { .. } | Role::ReceivedCount | Role::Inner => {
                    *scoped = false;
                    Retention::NotRetained
                }
                _ => {
                    *scoped = false;
                    Retention::Unknown
                }
            })
        })
        .collect()
}

/// A listener as the delegate `addEventListener` registers: the bridge into
/// the function, the delegate's signature and its interface, read from its
/// `Event<F, IID, Slots>` as any `Delegate<F, IID>` parameter's are.
/// A `Role::Delegate`, as a parameter taking one has.
pub(crate) fn listener_delegate(snapshot: &SemanticSnapshot, ty: TypeId) -> Result<Role, String> {
    let Some((function, kind @ ClosureKind::Delegate(_))) = closure(snapshot, ty) else {
        return Err(
            "an event listener whose type is not a delegate (`Event<F, IID, Slots>`)".to_owned(),
        );
    };
    match closure_slots(snapshot, "addEventListener", "listener", function, kind)?.pop() {
        Some((_, role @ Role::Delegate { .. })) => Ok(role),
        _ => Err(
            "an event listener whose type is not a delegate (`Event<F, IID, Slots>`)".to_owned(),
        ),
    }
}

/// What the bridge of the callback type `function` converts among its C
/// parameters (`callback_slots`), which are the function's own in order.
fn bridging_of(snapshot: &SemanticSnapshot, function: TypeId) -> super::Bridging {
    let Some(TypeKind::Function(signature)) = snapshot
        .types
        .get(function.0 as usize)
        .map(|record| &record.kind)
    else {
        return super::Bridging::default();
    };
    snapshot
        .signatures
        .get(signature.0 as usize)
        .and_then(|signature| callback_slots(snapshot, signature))
        .map(|(_, bridging)| bridging)
        .unwrap_or_default()
}

/// The C signature of a closure's bridge: [`abi_type`]'s for its function
/// type, except that a `string` result is answered as a `char *` C owns
/// ([`owned_string`]). Only here, since only a bridge converts a result: a
/// function pointer C calls directly, or a record's member, has no bridge
/// to copy one, and still refuses it.
fn callback_signature(
    snapshot: &SemanticSnapshot,
    function: TypeId,
) -> Option<std::sync::Arc<FnPointer>> {
    let owned = match &snapshot.types.get(function.0 as usize)?.kind {
        TypeKind::Function(id) => snapshot
            .signatures
            .get(id.0 as usize)
            .filter(|signature| is_c_string(snapshot, signature.return_type)),
        #[expect(
            clippy::match_same_arms,
            reason = "keep audited semantic type variants explicit"
        )]
        TypeKind::NonPrimitive | TypeKind::UniqueSymbol => None,
        _ => None,
    };
    let Some(signature) = owned else {
        return match abi_type(snapshot, function)? {
            Type::FnPointer(declared) => Some(declared),
            _ => None,
        };
    };
    let (parameters, _) = callback_slots(snapshot, signature)?;
    if parameters.iter().any(|ty| matches!(ty, Type::Record(_))) {
        return None;
    }
    Some(std::sync::Arc::new(FnPointer::spell(
        parameters,
        owned_c_string(),
    )))
}

/// The C parameters one `Closure<F>` or `ScopedClosure<F>` becomes: the
/// callback with the context as its last parameter, the context, and for a
/// retained closure the function that releases it.
fn closure_slots(
    snapshot: &SemanticSnapshot,
    name: &str,
    parameter: &str,
    function: TypeId,
    kind: ClosureKind,
) -> Result<Vec<(Type, Role)>, String> {
    // A block's `string` is an `NSString`, which `block_role` spells, and
    // its result is not one a bridge answers.
    let declared = match kind {
        ClosureKind::Block => match abi_type(snapshot, function) {
            Some(Type::FnPointer(declared)) => Some(declared),
            _ => None,
        },
        _ => callback_signature(snapshot, function),
    };
    let Some(declared) = declared else {
        return Err(format!(
            "foreign function `{name}` closure parameter `{parameter}` whose signature has no native ABI type"
        ));
    };
    let context = Type::Pointer(Pointee::Void);
    if matches!(kind, ClosureKind::Block) {
        return Ok(vec![(context, block_role(&declared))]);
    }
    let mut callback = declared.parameters.clone();
    callback.push(context.clone());
    let bridge = std::sync::Arc::new(FnPointer::spell(callback, (*declared.result).clone()));
    match kind {
        // `Invoke` answers an HRESULT, which the adapter supplies; a delegate
        // with a result of its own writes it through a parameter, which is
        // not built.
        ClosureKind::Delegate(iid) if *declared.result == Type::Void => {
            return Ok(vec![(
                context,
                Role::Delegate {
                    bridge,
                    signature: declared,
                    iid,
                },
            )]);
        }
        ClosureKind::Delegate(_) => {
            return Err(format!(
                "foreign function `{name}` delegate parameter `{parameter}` whose function returns a value; a delegate's result is not built"
            ));
        }
        _ => {}
    }
    let lifetime = match kind {
        // A block and a delegate returned above.
        ClosureKind::Scoped | ClosureKind::Block | ClosureKind::Delegate(_) => Lifetime::Call,
        ClosureKind::Once => Lifetime::Once,
        ClosureKind::Retained | ClosureKind::Erased(_) => Lifetime::Notified,
    };
    // What C's parameter is: the bridge's own type, or for an erased closure
    // `GCallback`, which the bridge is converted to.
    let slot = match kind {
        ClosureKind::Erased(_) => Type::FnPointer(std::sync::Arc::new(FnPointer::spell(
            Vec::new(),
            Type::Void,
        ))),
        ClosureKind::Scoped
        | ClosureKind::Once
        | ClosureKind::Retained
        | ClosureKind::Block
        | ClosureKind::Delegate(_) => Type::FnPointer(bridge.clone()),
    };
    let bridging = bridging_of(snapshot, function);
    let mut slots = vec![
        (
            slot,
            Role::Closure {
                lifetime,
                bridge,
                bridging,
            },
        ),
        (context.clone(), Role::ClosureData),
    ];
    match kind {
        ClosureKind::Scoped | ClosureKind::Once | ClosureKind::Block | ClosureKind::Delegate(_) => {
        }
        ClosureKind::Retained => slots.push((
            Type::FnPointer(std::sync::Arc::new(FnPointer::spell(
                vec![context],
                Type::Void,
            ))),
            Role::ClosureNotify,
        )),
        // The destroy function's C type is the binding's to state: C libraries
        // do not agree on one, and GLib's takes the `GClosure` second.
        ClosureKind::Erased(notify) => {
            let Some(Type::FnPointer(notify)) = abi_type(snapshot, notify) else {
                return Err(format!(
                    "foreign function `{name}` closure parameter `{parameter}` whose destroy function has no native ABI type"
                ));
            };
            if notify.parameters.first() != Some(&context) || *notify.result != Type::Void {
                return Err(format!(
                    "foreign function `{name}` closure parameter `{parameter}` whose destroy function does not take the context first and return nothing"
                ));
            }
            slots.push((Type::FnPointer(notify), Role::ClosureNotify));
        }
    }
    Ok(slots)
}

/// A TypeScript function crossing as the Objective-C block of type
/// `declared`: its one C slot is the block's address, and the trampoline the
/// block's invoke calls takes the closure's context after the block's own
/// parameters.
///
/// A `string` parameter is the `NSString *` Objective-C gives a block, as
/// Swift's `String` parameter of a closure bridges one -- not the C string
/// a callback's is -- and the bridge copies its text in for the call
/// ([`lent_ns_string`]): a completion handler's string reads as a string.
pub(crate) fn block_role(declared: &FnPointer) -> Role {
    let c_string = Encoding::Utf8.c_type();
    let parameters: Vec<Type> = declared
        .parameters
        .iter()
        .map(|ty| {
            if *ty == c_string {
                Type::Pointer(Pointee::Opaque(Handle::ns_string()))
            } else {
                ty.clone()
            }
        })
        .collect();
    let signature = std::sync::Arc::new(FnPointer::spell(
        parameters.clone(),
        (*declared.result).clone(),
    ));
    let mut callback = parameters;
    callback.push(Type::Pointer(Pointee::Void));
    let bridge = std::sync::Arc::new(FnPointer::spell(callback, (*declared.result).clone()));
    Role::Block { bridge, signature }
}

/// The C signature the Objective-C runtime calls a method of a class the
/// program writes with: the receiver, `_cmd`, then each parameter's C type, and
/// the result's. A parameter or result with no C type is refused by name,
/// since the runtime passes nothing a TypeScript value could be made of.
///
/// # Errors
///
/// The parameter or the result that has no C type.
pub(crate) fn imp_signature(
    snapshot: &SemanticSnapshot,
    receiver: Pointee,
    signature: &nts_semantic_schema::SignatureRecord,
) -> Result<FnPointer, String> {
    let mut parameters = vec![Type::Pointer(receiver), Type::Pointer(Pointee::Void)];
    // A plain `number` is Swift's `Double`, as a method of the program's is
    // written in Swift.
    let ty_of = |ty: TypeId| {
        abi_type(snapshot, ty).or_else(|| {
            matches!(
                snapshot.types.get(ty.0 as usize).map(|record| &record.kind),
                Some(TypeKind::Number)
            )
            .then_some(Type::Scalar(Scalar::Double))
        })
    };
    // A `string` parameter is the `NSString *` the runtime passes, copied
    // into the program's string where the entry point calls the method
    // (`lent_ns_string`). A `string` result is the `NSString *` the entry
    // point makes of the method's, answered at +0 (`answered_ns_string`).
    let passable = |name: &str, ty: TypeId| {
        ty_of(ty)
            .or_else(|| {
                is_c_string(snapshot, ty)
                    .then(|| Type::Pointer(Pointee::Opaque(Handle::ns_string())))
            })
            .filter(|ty| *ty != Type::Void)
            .ok_or_else(|| {
                format!("parameter `{name}`, whose type has no C type the runtime could pass")
            })
    };
    for parameter in &signature.parameters {
        // Labels -- `mouseDown(labels: { with: NSEvent })`, Swift's
        // `mouseDown(with:)` -- are what a send passes: one argument each, in
        // the order they are declared.
        if ty_of(parameter.ty).is_none()
            && let Some(labels) = labels_of(snapshot, parameter.ty)
        {
            for (key, ty) in labels {
                parameters.push(passable(&format!("{}.{key}", parameter.name), ty)?);
            }
            continue;
        }
        parameters.push(passable(&parameter.name, parameter.ty)?);
    }
    let result = ty_of(signature.return_type)
        .or_else(|| {
            is_c_string(snapshot, signature.return_type)
                .then(|| Type::Pointer(Pointee::Opaque(Handle::ns_string())))
        })
        .ok_or("a result whose type has no C type the runtime could take")?;
    Ok(FnPointer::spell(parameters, result))
}

/// The C signature of a `GObject` virtual function's slot, as the class struct
/// declares it: the instance, as the overridden declaration's `this` is, then
/// its parameters exactly as a call of the declaration would pass them
/// (`from_signature`, with its `@ntsDefault`s, so an optional out slot is the
/// pointer it is, and its `@ntsThrows`, so the `GError **` a failing slot
/// reports through is that slot). What a subclass's entry point is defined as,
/// so that it is exactly the slot's type.
pub(crate) fn vfunc_signature(
    snapshot: &SemanticSnapshot,
    receiver: Pointee,
    signature: &nts_semantic_schema::SignatureRecord,
    throws: Option<(&str, &str)>,
    defaults: &[(String, ParameterDefault)],
) -> Result<FnPointer, String> {
    let slot = Function::from_signature(
        snapshot,
        "the virtual function".to_owned(),
        signature,
        None,
        throws,
        defaults,
        (None, &[]),
    )?;
    let parameters = std::iter::once(Type::Pointer(receiver))
        .chain(slot.parameters)
        .collect();
    Ok(FnPointer::spell(parameters, slot.result))
}

/// When a closure lent to C is given back, and by whom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lifetime {
    /// After the call that lent it (`ScopedClosure`): C calls it only during
    /// that call.
    Call,
    /// When C calls the destroy function passed beside it (`Closure`,
    /// `ErasedClosure`).
    Notified,
    /// By the bridge, after C's one call of it (`OnceClosure`): GIO's
    /// `GAsyncReadyCallback`, which comes with no destroy function.
    Once,
}

/// Which closure a `c:` parameter asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ClosureKind {
    /// `ScopedClosure<F>`: called only during the call.
    Scoped,
    /// `OnceClosure<F>`: called once, later, then never again.
    Once,
    /// `Closure<F>`: kept, and released by a `void (*)(void *)`.
    Retained,
    /// `ErasedClosure<F, N>`: kept, handed over as `GCallback`, and released
    /// by a destroy function of type `N`.
    Erased(TypeId),
    /// `Block<F>` (`objc:types`): an Objective-C block, which carries its
    /// own context and is released by the block runtime, not by a destroy
    /// function beside it.
    Block,
    /// `Delegate<F, IID>` (`winrt:types`): a COM object whose interface is
    /// `IID`, which the callee may keep and COM's own count releases.
    Delegate(std::sync::Arc<str>),
}

/// The event an `Event<F, IID, Slots>` (`winrt:types`) is for: its `Slots`,
/// `"<IID> <add> <remove>"` -- the interface declaring the event, and the
/// slots of its `add_` and `remove_`. Read from the object beside `F`, where
/// [`closure`] reads the delegate's markers.
pub(crate) fn event_slots(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<(String, u32, u32)> {
    let kind_of = |id: TypeId| snapshot.types.get(id.0 as usize).map(|record| &record.kind);
    let TypeKind::Intersection(parts) = kind_of(ty)? else {
        return None;
    };
    let text = parts.iter().find_map(|part| {
        let TypeKind::Object { properties } = kind_of(*part)? else {
            return None;
        };
        let event = properties.iter().find(|p| p.name.is_name("__c_event"))?;
        let defined = match kind_of(event.ty)? {
            TypeKind::Union(members) => members
                .iter()
                .copied()
                .find(|member| !matches!(kind_of(*member), Some(TypeKind::Undefined)))?,
            #[expect(
                clippy::match_same_arms,
                reason = "keep audited semantic type variants explicit"
            )]
            TypeKind::NonPrimitive | TypeKind::UniqueSymbol => event.ty,
            _ => event.ty,
        };
        match kind_of(defined)? {
            TypeKind::Literal(LiteralValue::String(text)) => text.as_utf8().map(str::to_owned),
            #[expect(
                clippy::match_same_arms,
                reason = "keep audited semantic type variants explicit"
            )]
            TypeKind::NonPrimitive | TypeKind::UniqueSymbol => None,
            _ => None,
        }
    })?;
    let mut words = text.split_whitespace();
    let iid = words.next()?.to_owned();
    let add = words.next()?.parse().ok()?;
    let remove = words.next()?.parse().ok()?;
    (words.next().is_none() && is_interface_id(&iid)).then_some((iid, add, remove))
}

/// The `F` of a `Closure<F>`, `ScopedClosure<F>` or any other closure marker:
/// the value it is, since the marker is optional and never exists.
pub(crate) fn closure_function(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<TypeId> {
    closure(snapshot, ty).map(|(function, _)| function)
}

/// The function type inside a `Closure<F>` or `ScopedClosure<F>`, and whether
/// it is the scoped one.
///
/// Both are `F & { readonly __c_closure?: "retained" | "scoped" }`. The marker
/// is optional so that an arrow, which has no such property, is assignable --
/// which is also why this reads it directly rather than through the schema's
/// `marker`, which accepts required properties only.
fn closure(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<(TypeId, ClosureKind)> {
    let kind_of = |id: TypeId| snapshot.types.get(id.0 as usize).map(|record| &record.kind);
    // An optional property reads as `T | undefined`: the `T`.
    let defined = |id: TypeId| -> Option<TypeId> {
        match kind_of(id)? {
            TypeKind::Union(members) => members
                .iter()
                .copied()
                .find(|member| !matches!(kind_of(*member), Some(TypeKind::Undefined))),
            #[expect(
                clippy::match_same_arms,
                reason = "keep audited semantic type variants explicit"
            )]
            TypeKind::NonPrimitive | TypeKind::UniqueSymbol => Some(id),
            _ => Some(id),
        }
    };
    let TypeKind::Intersection(parts) = kind_of(ty)? else {
        return None;
    };
    let mut function = None;
    let mut marker = None;
    let mut notify = None;
    let mut iid = None;
    for part in parts {
        match kind_of(*part)? {
            TypeKind::Function(_) => function = Some(*part),
            TypeKind::Object { properties } => {
                let closure = properties.iter().find(|p| p.name.is_name("__c_closure"))?;
                let TypeKind::Literal(LiteralValue::String(kind)) = kind_of(defined(closure.ty)?)?
                else {
                    return None;
                };
                marker = Some(kind.as_utf8()?);
                notify = properties
                    .iter()
                    .find(|p| p.name.is_name("__c_notify"))
                    .and_then(|p| defined(p.ty));
                iid = properties
                    .iter()
                    .find(|p| p.name.is_name("__c_iid"))
                    .and_then(|p| defined(p.ty))
                    .and_then(|id| match kind_of(id)? {
                        TypeKind::Literal(LiteralValue::String(iid)) => {
                            Some(std::sync::Arc::<str>::from(iid.as_utf8()?))
                        }
                        _ => None,
                    });
            }
            _ => return None,
        }
    }
    let kind = match marker? {
        "scoped" => ClosureKind::Scoped,
        "once" => ClosureKind::Once,
        "retained" => ClosureKind::Retained,
        "erased" => ClosureKind::Erased(notify?),
        "block" => ClosureKind::Block,
        "delegate" => ClosureKind::Delegate(iid?),
        _ => return None,
    };
    Some((function?, kind))
}

/// `CStrings<Q>`, `CBytes<Q>` or `CHandles<H, Q>`, possibly `Counted<…>`,
/// possibly `| null`, as declared.
struct NativeArray {
    /// `Role::Strings`, `Role::Bytes` or `Role::Handles`: what the call makes
    /// of it.
    role: Role,
    /// The argument as the program holds it: `string[]`, or the
    /// `Uint8Array`'s view.
    managed: HirType,
    /// The whole parameter's C type: `char **`, `const uint8_t *`, ...
    c: Type,
    nullable: bool,
    /// The length slot's C type, and whether it comes after the array.
    count: Option<(TypeId, bool)>,
    /// The part the markers are intersected with: the array itself.
    value: TypeId,
}

/// The argument's representation where a parameter is `CStrings`, `CBytes`
/// or `CHandles`: the value the markers are intersected with, which has one where
/// the markers have none.
pub(crate) fn native_array_argument(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<HirType> {
    native_array(snapshot, ty).map(|array| array.managed)
}

/// The array a `CHandles` type is, beside its markers: what a callback that
/// C hands an array of objects (`nts_array_from_handles`) takes it as. The
/// markers are optional and never exist, so the value is exactly the array.
pub(crate) fn lent_handles_value(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<TypeId> {
    native_array(snapshot, ty)
        .filter(|array| array.role == Role::Handles && !array.nullable)
        .map(|array| array.value)
}

/// Whether a parameter is `CHandles`: an array of handles C is lent as its
/// element block.
pub(crate) fn lends_handles(snapshot: &SemanticSnapshot, ty: TypeId) -> bool {
    native_array(snapshot, ty).is_some_and(|array| array.role == Role::Handles)
}

/// Whether a parameter type is an array the callee fills with records
/// (`FilledArray<T>`).
pub(crate) fn fills_records(snapshot: &SemanticSnapshot, ty: TypeId) -> bool {
    native_array(snapshot, ty).is_some_and(|array| matches!(array.role, Role::FilledRecords(_)))
}

/// Read a `CStrings`, `CBytes` or `CHandles` parameter type, or `None` for
/// any other.
///
/// The markers sit on object types intersected with the value -- a
/// `readonly string[]`, a `Uint8Array` -- the way `Closure`'s sit on the
/// function type, so this reads the parts of one intersection and nothing
/// deeper. A part is a marker when every property it has is one; the value
/// is the other part, and is an object type with properties of its own.
#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn native_array(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<NativeArray> {
    let kind_of = |id: TypeId| snapshot.types.get(id.0 as usize).map(|record| &record.kind);
    // An optional marker reads as `T | undefined`: the `T`.
    let defined = |id: TypeId| -> Option<TypeId> {
        match kind_of(id)? {
            TypeKind::Union(members) => members
                .iter()
                .copied()
                .find(|member| !matches!(kind_of(*member), Some(TypeKind::Undefined))),
            #[expect(
                clippy::match_same_arms,
                reason = "keep audited semantic type variants explicit"
            )]
            TypeKind::NonPrimitive | TypeKind::UniqueSymbol => Some(id),
            _ => Some(id),
        }
    };
    let text = |id: TypeId| match kind_of(defined(id)?)? {
        TypeKind::Literal(LiteralValue::String(text)) => text.as_utf8().map(str::to_owned),
        #[expect(
            clippy::match_same_arms,
            reason = "keep audited semantic type variants explicit"
        )]
        TypeKind::NonPrimitive | TypeKind::UniqueSymbol => None,
        _ => None,
    };
    let (ty, nullable) = match kind_of(ty)? {
        TypeKind::Union(parts) => {
            let [a, b] = parts.as_slice() else {
                return None;
            };
            // `| null`, or `| undefined` -- an optional property's -- which a
            // lent array has one absence for, the NULL C is passed.
            match (kind_of(*a)?, kind_of(*b)?) {
                (TypeKind::Null | TypeKind::Undefined, _) => (*b, true),
                (_, TypeKind::Null | TypeKind::Undefined) => (*a, true),
                #[expect(
                    clippy::match_same_arms,
                    reason = "keep audited semantic type variants explicit"
                )]
                (TypeKind::NonPrimitive | TypeKind::UniqueSymbol, _)
                | (_, TypeKind::NonPrimitive | TypeKind::UniqueSymbol) => return None,
                _ => return None,
            }
        }
        _ => (ty, false),
    };
    let TypeKind::Intersection(parts) = kind_of(ty)? else {
        return None;
    };
    let mut strings = None;
    let mut bytes = None;
    let mut elements = None;
    let mut handles = None;
    let mut records = None;
    let mut filled = false;
    let mut booleans = None;
    let mut value = None;
    let mut count = None;
    let mut after = true;
    for part in parts {
        let markers = match kind_of(*part)? {
            TypeKind::Object { properties }
                if !properties.is_empty()
                    && properties.iter().all(|p| {
                        p.name
                            .public_name()
                            .is_some_and(|name| name.starts_with("__c_"))
                    }) =>
            {
                properties
            }
            _ => {
                if value.replace(*part).is_some() {
                    return None;
                }
                continue;
            }
        };
        for property in markers {
            match property.name.public_name()? {
                "__c_strings" => strings = Some(text(property.ty)?),
                "__c_bytes" => bytes = Some(text(property.ty)?),
                "__c_elements" => elements = Some(text(property.ty)?),
                "__c_handles" => handles = Some(text(property.ty)?),
                "__c_records" => records = Some(defined(property.ty)?),
                "__c_filled" => filled = true,
                "__c_booleans" => booleans = Some(text(property.ty)?),
                "__c_count" => count = Some(defined(property.ty)?),
                "__c_count_at" => after = text(property.ty)? == "after",
                _ => return None,
            }
        }
    }
    let value = value?;
    // The Windows Runtime's arrays that are not C's: booleans, and arrays
    // the callee fills.
    let windows = match booleans {
        Some(access) => Some(booleans_array(snapshot, value, &access)),
        None if filled => Some(filled_array(
            snapshot,
            value,
            (strings.clone(), handles.clone(), records),
        )),
        None => None,
    };
    if let Some(parts) = windows {
        let (role, managed, c) = parts?;
        return Some(NativeArray {
            role,
            managed,
            c,
            nullable,
            count: count.map(|ty| (ty, after)),
            value,
        });
    }
    let char = Pointee::Scalar(Scalar::Char);
    let (role, managed, c) = match (strings, bytes, elements, handles) {
        (None, None, None, None) if records.is_some() => records_array(snapshot, value, records?)?,
        // Windows Runtime strings, `HStrings` in `winrt:types`.
        (Some(spelling), None, None, None) if spelling == "hstring" => {
            hstrings_array(snapshot, value)?
        }
        // A typed array's elements, spelled as C spells them: the spelling
        // names the element, and must name the array's own. Borrowed as bytes
        // are -- `nts_view_bytes` is the elements' address whatever they are.
        (None, None, Some(spelling), None) => borrowed_elements(snapshot, value, &spelling)?,
        (Some(spelling), None, None, None) => cstrings_array(snapshot, value, &spelling)?,
        (None, Some(spelling), None, None) => {
            // A view of bytes, whatever TypeScript calls its class: what the
            // program passes is its storage.
            let managed = super::lower::representation(snapshot, value)?;
            let HirType::Managed(ManagedType::View(element)) = &managed else {
                return None;
            };
            if *element.value_type()
                != (HirType::Int {
                    bits: 8,
                    signed: false,
                })
            {
                return None;
            }
            let pointee = match spelling.as_str() {
                "const uint8_t" => Pointee::Const(Box::new(Pointee::Scalar(Scalar::UInt8))),
                "uint8_t" => Pointee::Scalar(Scalar::UInt8),
                "const char" => Pointee::Const(Box::new(char)),
                "const void" => Pointee::Const(Box::new(Pointee::Void)),
                "void" => Pointee::Void,
                _ => return None,
            };
            (
                Role::Bytes(element.value_type().clone()),
                managed,
                Type::Pointer(pointee),
            )
        }
        (None, None, None, Some(spelling)) => handles_array(snapshot, value, &spelling)?,
        _ => return None,
    };
    Some(NativeArray {
        role,
        managed,
        c,
        nullable,
        count: count.map(|ty| (ty, after)),
        value,
    })
}

/// A typed array's elements (`CElements<A, Q>`), spelled as C spells them:
/// the spelling names the element, and must name the array's own. Borrowed as
/// bytes are -- `nts_view_bytes` is the elements' address whatever they are.
fn borrowed_elements(
    snapshot: &SemanticSnapshot,
    value: TypeId,
    spelling: &str,
) -> Option<(Role, HirType, Type)> {
    let managed = super::lower::representation(snapshot, value)?;
    let HirType::Managed(ManagedType::View(element)) = &managed else {
        return None;
    };
    let (constant, scalar) = match spelling.strip_prefix("const ") {
        Some(bare) => (true, bare),
        None => (false, spelling),
    };
    let (scalar, wants) = match scalar {
        "int8_t" => (
            Scalar::Int8,
            HirType::Int {
                bits: 8,
                signed: true,
            },
        ),
        "int16_t" => (
            Scalar::Int16,
            HirType::Int {
                bits: 16,
                signed: true,
            },
        ),
        "uint16_t" => (
            Scalar::UInt16,
            HirType::Int {
                bits: 16,
                signed: false,
            },
        ),
        "int32_t" => (
            Scalar::Int32,
            HirType::Int {
                bits: 32,
                signed: true,
            },
        ),
        "uint32_t" => (
            Scalar::UInt32,
            HirType::Int {
                bits: 32,
                signed: false,
            },
        ),
        "float" => (Scalar::Float, HirType::Float { bits: 32 }),
        "double" => (Scalar::Double, HirType::Float { bits: 64 }),
        _ => return None,
    };
    if *element.value_type() != wants {
        return None;
    }
    let pointee = if constant {
        Pointee::Const(Box::new(Pointee::Scalar(scalar)))
    } else {
        Pointee::Scalar(scalar)
    };
    Some((Role::Bytes(wants), managed, Type::Pointer(pointee)))
}

/// A `CHandles<H, Q>` array's parts: its block is C's array of pointers to
/// the handles, typed as the handle's own struct, or `void` where `Q` says.
/// `CStrings<Q>`: a `string[]` as a NULL-terminated `char **`, its pointers
/// and characters `const` as `spelling` says.
fn cstrings_array(
    snapshot: &SemanticSnapshot,
    value: TypeId,
    spelling: &str,
) -> Option<(Role, HirType, Type)> {
    let kind_of = |id: TypeId| snapshot.types.get(id.0 as usize).map(|record| &record.kind);
    let TypeKind::Array(element) = kind_of(value)? else {
        return None;
    };
    if !matches!(kind_of(*element)?, TypeKind::String) {
        return None;
    }
    let char = Pointee::Scalar(Scalar::Char);
    let c = match spelling {
        "char" => Type::Pointer(Pointee::Pointer(Box::new(char))),
        "const" => Type::Pointer(Pointee::Pointer(Box::new(Pointee::Const(Box::new(char))))),
        "const const" => Type::Pointer(Pointee::Const(Box::new(Pointee::Pointer(Box::new(
            Pointee::Const(Box::new(char)),
        ))))),
        _ => return None,
    };
    let managed = HirType::Managed(ManagedType::Array(Box::new(HirType::Managed(
        ManagedType::String,
    ))));
    Some((Role::Strings, managed, c))
}

/// `CopiedArray<T>`: an array of plain objects as a block of the struct `T`,
/// each copied into it for the call. Not a struct holding a string, whose
/// `HSTRING`s would each be lent for the call from inside the copy's loop.
fn records_array(
    snapshot: &SemanticSnapshot,
    value: TypeId,
    record: TypeId,
) -> Option<(Role, HirType, Type)> {
    let managed = super::lower::representation(snapshot, value)?;
    let HirType::Managed(ManagedType::Array(element)) = &managed else {
        return None;
    };
    if !matches!(**element, HirType::Managed(ManagedType::Object(_))) {
        return None;
    }
    let record = schema::copied_struct(snapshot, record)?;
    if record.fields.iter().any(|field| matches!(&field.ty, Pointee::Pointer(held) if matches!(&**held, Pointee::Opaque(handle) if *handle == Handle::hstring()))) {
        return None;
    }
    Some((
        Role::Records(record.clone()),
        managed,
        Type::Pointer(Pointee::Record(record)),
    ))
}

/// `Booleans` or `FilledBooleans`: a `boolean[]`'s own elements, one byte
/// each as the Windows Runtime's booleans are, read (`const`) or filled.
fn booleans_array(
    snapshot: &SemanticSnapshot,
    value: TypeId,
    access: &str,
) -> Option<(Role, HirType, Type)> {
    let managed = super::lower::representation(snapshot, value)?;
    if managed != HirType::Managed(ManagedType::Array(Box::new(HirType::Bool))) {
        return None;
    }
    let byte = Pointee::Scalar(Scalar::Bool8);
    let c = match access {
        "read" => Type::Pointer(Pointee::Const(Box::new(byte))),
        "filled" => Type::Pointer(byte),
        _ => return None,
    };
    Some((Role::Booleans, managed, c))
}

/// An array the callee fills (`FilledHandles`, `FilledStrings`,
/// `FilledArray` in `winrt:types`): the one marker beside `__c_filled`
/// says of what. C's parameter is what the unfilled marker's is -- a block
/// of handles, of `HSTRING`s, of the struct -- written instead of read.
fn filled_array(
    snapshot: &SemanticSnapshot,
    value: TypeId,
    (strings, handles, records): (Option<String>, Option<String>, Option<TypeId>),
) -> Option<(Role, HirType, Type)> {
    match (strings.as_deref(), handles.as_deref(), records) {
        (Some("hstring"), None, None) => {
            hstrings_array(snapshot, value).map(|(_, managed, c)| (Role::FilledStrings, managed, c))
        }
        (None, Some("element"), None) => handles_array(snapshot, value, "element")
            .map(|(_, managed, c)| (Role::FilledHandles, managed, c)),
        (None, None, Some(record)) => {
            let managed = super::lower::representation(snapshot, value)?;
            let HirType::Managed(ManagedType::Array(element)) = &managed else {
                return None;
            };
            if !matches!(**element, HirType::Managed(ManagedType::Object(_))) {
                return None;
            }
            // Strings and all: a struct the callee wrote is copied out as a
            // `Copied<T>` result is, each `HSTRING` into a `string`.
            let record = schema::copied_struct(snapshot, record)?;
            let c = Type::Pointer(Pointee::Record(record.clone()));
            Some((Role::FilledRecords(record), managed, c))
        }
        _ => None,
    }
}

/// `HStrings`: a `string[]` as the Windows Runtime's block of `HSTRING`s,
/// one per element, which the runtime makes and nothing else reads.
fn hstrings_array(snapshot: &SemanticSnapshot, value: TypeId) -> Option<(Role, HirType, Type)> {
    let kind_of = |id: TypeId| snapshot.types.get(id.0 as usize).map(|record| &record.kind);
    let TypeKind::Array(element) = kind_of(value)? else {
        return None;
    };
    if !matches!(kind_of(*element)?, TypeKind::String) {
        return None;
    }
    let managed = HirType::Managed(ManagedType::Array(Box::new(HirType::Managed(
        ManagedType::String,
    ))));
    Some((
        Role::HStrings,
        managed,
        Type::Pointer(Pointee::Pointer(Box::new(Pointee::Void))),
    ))
}

fn handles_array(
    snapshot: &SemanticSnapshot,
    value: TypeId,
    spelling: &str,
) -> Option<(Role, HirType, Type)> {
    let managed = super::lower::representation(snapshot, value)?;
    let HirType::Managed(ManagedType::Array(element)) = &managed else {
        return None;
    };
    let HirType::NativePointer(pointee @ Pointee::Opaque(_)) = &**element else {
        return None;
    };
    let pointee = match spelling {
        "element" => pointee.clone(),
        "void" => Pointee::Void,
        _ => return None,
    };
    Some((
        Role::Handles,
        managed,
        Type::Pointer(Pointee::Pointer(Box::new(pointee))),
    ))
}

/// The C slots a `CStrings`, `CBytes` or `CHandles` parameter occupies, `at` being the
/// first one's index: the array, and its length before or after it.
fn array_slots(
    snapshot: &SemanticSnapshot,
    name: &str,
    parameter: &str,
    array: &NativeArray,
    at: usize,
) -> Result<Vec<(Type, Role)>, String> {
    let Some((count, after)) = array.count else {
        return Ok(vec![(array.c.clone(), array.role.clone())]);
    };
    let Some(length @ Type::Scalar(_)) = abi_type(snapshot, count) else {
        return Err(format!(
            "foreign function `{name}` parameter `{parameter}`: a `Counted` length that is not a C integer brand"
        ));
    };
    Ok(if after {
        vec![
            (array.c.clone(), array.role.clone()),
            (
                length,
                Role::Length {
                    array: at,
                    nullable: array.nullable,
                },
            ),
        ]
    } else {
        vec![
            (
                length,
                Role::Length {
                    array: at + 1,
                    nullable: array.nullable,
                },
            ),
            (array.c.clone(), array.role.clone()),
        ]
    })
}

/// A `Promise<T>` a foreign function answers under the plain ABI: the
/// runtime's `NtsPromise *`, made by the host (`nts_promise_new`) and answered
/// owned -- one reference, the program's -- which the host settles later from
/// its own event loop, inside the program's environment, with the fulfil call
/// for `T`'s representation or `nts_promise_reject`. `await` and `.then` need
/// nothing more than a promise the runtime made. The Chromium lane's request
/// 12: Blink's promise-returning members, `requestFullscreen()` among them.
///
/// A result only. A promise *passed* to a foreign function is a value C
/// would have to hold and count, which nothing here asks for.
fn promised(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<Type> {
    match super::lower::representation(snapshot, ty)? {
        HirType::Managed(promise @ ManagedType::Promise(_)) => Some(Type::Managed(promise)),
        _ => None,
    }
}

/// A `Closure<F>` (or `Closure<F> | null`) a foreign function answers: a
/// closure the program made and lent, handed back. A retained closure crosses
/// to C as its bridge and its context, and the context *is* the program's
/// closure object (`nts_closure_lend` retains it and returns it), so the host
/// returns that pointer -- retained, one reference, the program's, as a
/// promise result is answered -- and it is the program's closure again:
/// callable through its own dispatch, and `===` the value the program lent.
/// NULL is `null`. The Chromium lane's request 14: an event handler
/// attribute's getter, `button.onclick`, reads back the handler the program
/// set.
///
/// Only a *retained* closure: a scoped one is lent for one call and the host
/// holds nothing to return. And only one the program lent -- a pointer the
/// host made itself is not a closure object, which is the host's contract to
/// keep, as handing back an `NtsPromise *` it did not make would be.
fn returned_closure(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<Type> {
    let kind = |id: TypeId| snapshot.types.get(id.0 as usize).map(|record| &record.kind);
    let closure_part = match kind(ty)? {
        TypeKind::Union(members) => match members.as_slice() {
            [a, b] if matches!(kind(*a), Some(TypeKind::Null)) => *b,
            [a, b] if matches!(kind(*b), Some(TypeKind::Null)) => *a,
            _ => return None,
        },
        #[expect(
            clippy::match_same_arms,
            reason = "keep audited semantic type variants explicit"
        )]
        TypeKind::NonPrimitive | TypeKind::UniqueSymbol => ty,
        _ => ty,
    };
    let (_, ClosureKind::Retained) = closure(snapshot, closure_part)? else {
        return None;
    };
    // The whole type's representation, `| null` included: a nullable object
    // is the same pointer, and NULL is `null`.
    match super::lower::representation(snapshot, ty)? {
        HirType::Managed(object @ ManagedType::Object(_)) => Some(Type::Managed(object)),
        _ => None,
    }
}

/// A type under `@ntsAbi managed`, which passes the managed value itself.
fn managed_abi_type(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<Type> {
    match super::lower::representation(snapshot, ty)? {
        HirType::Void => Some(Type::Void),
        HirType::Bool => Some(Type::Bool),
        HirType::Float { bits: 64 } => Some(Type::Scalar(Scalar::Double)),
        HirType::Managed(ManagedType::Object(_))
            if matches!(snapshot.types.get(ty.0 as usize)?.kind, TypeKind::Tuple(_)) =>
        {
            None
        }
        HirType::Managed(ty) => Some(Type::Managed(ty)),
        HirType::Erased => Some(Type::Erased),
        HirType::BigInt => Some(Type::BigInt),
        _ => None,
    }
}

/// The C result a returned `string[]` or `string` is read from: borrowed
/// until `@ntsFree` says otherwise, which makes it `char **` / `char *` --
/// the rule both follow, and `GLib`'s own spelling of both.
fn returned_text(array: bool, string: Option<&ReturnedString>) -> Option<Type> {
    let char = Pointee::Scalar(Scalar::Char);
    if array {
        Some(Type::Pointer(Pointee::Const(Box::new(Pointee::Pointer(
            Box::new(Pointee::Const(Box::new(char))),
        )))))
    } else if string.is_some_and(|string| string.view) {
        Some(Type::Pointer(Pointee::Const(Box::new(Pointee::Opaque(
            Handle {
                tag: "NtsStringView".to_owned(),
                ancestors: Vec::new(),
                family: Family::C,
                interface: false,
                spelling: Spelling::Tag,
            },
        )))))
    } else if string.is_some() {
        Some(Type::Pointer(Pointee::Const(Box::new(char))))
    } else {
        None
    }
}

/// The `@ntsThrows` parameter: C's `E **error`, and the converter that makes
/// a reported error its message.
///
/// Optional, so its type is `T | undefined` -- and `T` is `Ptr<E | null> |
/// null`. The pointer-to-pointer member is the slot; the absent ones all mean
/// "no slot", which is what leaving it out says.
/// Every parameter the tags name exists, asked before any parameter is read
/// so that a refusal names the tag rather than the parameter it failed to
/// claim. An `@ntsThrows` naming none would leave the call with no slot, and
/// nothing it reported would ever be thrown; a default is for a parameter the
/// caller may leave out, and given to any other it would be text nothing
/// reads.
fn tags_name_parameters(
    name: &str,
    signature: &nts_semantic_schema::SignatureRecord,
    throws: Option<(&str, &str)>,
    defaults: &[(String, ParameterDefault)],
) -> Result<(), String> {
    let find = |named: &str| {
        signature
            .parameters
            .iter()
            .find(|parameter| parameter.name == named)
    };
    if let Some((slot, _)) = throws
        && find(slot).is_none()
    {
        return Err(format!(
            "foreign function `{name}` @ntsThrows names no parameter `{slot}`"
        ));
    }
    for (named, _) in defaults {
        match find(named) {
            None => {
                return Err(format!(
                    "foreign function `{name}` @ntsDefault names no parameter `{named}`"
                ));
            }
            Some(parameter) if !parameter.optional => {
                return Err(format!(
                    "foreign function `{name}` @ntsDefault for `{named}`, which is not optional"
                ));
            }
            Some(_) => {}
        }
    }
    Ok(())
}

/// What an `@ntsHresult` function hands back: an HRESULT, with the declared
/// result moved to a `Role::Result` slot at the end of the C parameters --
/// where a Windows Runtime method's `[out, retval]` is. For `@ntsHresult out`,
/// one slot per field of the declared object type, in its order: the `[out]`
/// parameters, then `returnValue`, the `[out, retval]`.
///
/// The slot holds what C writes: a pointer to a handle, a scalar, or an
/// `HSTRING` for an `HString` result. What reading it means -- a `+1` handle,
/// a string the caller must delete -- is the lowering's, where the call is.
fn hresult_result(
    snapshot: &SemanticSnapshot,
    name: &str,
    ty: TypeId,
    abi: Option<&str>,
    shape: Hresult,
    (parameters, roles): (&mut Vec<Type>, &mut Vec<Role>),
) -> Result<Returned, String> {
    let status = Returned {
        result: Type::Scalar(Scalar::Int32),
        array: None,
        dictionary: None,
        set: None,
        string: None,
        owned: false,
        program: None,
    };
    if shape == Hresult::Out {
        let fields = labels_of(snapshot, ty).ok_or_else(|| {
            format!("foreign function `{name}` is `@ntsHresult out` and its result is not an object type literal of required fields")
        })?;
        for (at, (field, ty)) in fields.iter().enumerate() {
            if field == "returnValue" && at + 1 != fields.len() {
                return Err(format!(
                    "foreign function `{name}` is `@ntsHresult out` with `returnValue`, the `[out, retval]`, before an `[out]` parameter"
                ));
            }
            let Some((pointer, written)) = written_slot(snapshot, name, *ty, abi)? else {
                return Err(format!(
                    "foreign function `{name}` is `@ntsHresult out` with a `void` field `{field}`"
                ));
            };
            // The slot is the record's storage, which cannot also be a field
            // of an object of the program's: a struct field is copied out
            // (`Copied<T>`).
            if written == Written::Record {
                return Err(format!(
                    "foreign function `{name}` is `@ntsHresult out` with a struct field `{field}`, which is refused"
                ));
            }
            received_count(written, (parameters, roles));
            parameters.push(pointer);
            roles.push(Role::Result {
                written,
                field: Some(field.as_str().into()),
            });
        }
        return Ok(status);
    }
    // A composable factory's outer and inner objects come before the result.
    if shape == Hresult::Composable {
        parameters.push(Type::Pointer(Pointee::Void));
        roles.push(Role::Outer);
        parameters.push(Type::Pointer(Pointee::Pointer(Box::new(Pointee::Void))));
        roles.push(Role::Inner);
    }
    if let Some((pointer, written)) = written_slot(snapshot, name, ty, abi)? {
        received_count(written, (&mut *parameters, &mut *roles));
        parameters.push(pointer);
        roles.push(Role::Result {
            written,
            field: None,
        });
    }
    Ok(status)
}

/// The count slot a received array's comes after: the Windows Runtime's
/// `ReceiveArray` is `UINT32 *count, T **elements`, in that order.
fn received_count(written: Written, (parameters, roles): (&mut Vec<Type>, &mut Vec<Role>)) {
    if matches!(
        written,
        Written::Received { .. }
            | Written::ReceivedHandles
            | Written::ReceivedStrings
            | Written::ReceivedElements
    ) {
        parameters.push(Type::Pointer(Pointee::Scalar(Scalar::UInt32)));
        roles.push(Role::ReceivedCount);
    }
}

/// The pointer C writes a value of TypeScript type `ty` through, and how the
/// slot is read after: `None` for `void`, which is written nowhere.
fn written_slot(
    snapshot: &SemanticSnapshot,
    name: &str,
    ty: TypeId,
    abi: Option<&str>,
) -> Result<Option<(Type, Written)>, String> {
    // A typed array can only be written as the Windows Runtime writes an
    // array it hands back: a pointer to its elements, beside their count.
    if let Some((scalar, kind)) = received_array(snapshot, ty) {
        return Ok(Some((
            Type::Pointer(Pointee::Pointer(Box::new(Pointee::Scalar(scalar)))),
            Written::Received { kind },
        )));
    }
    // An array of objects, as its block of interface pointers, which only
    // the runtime reads: `void **`.
    if received_handles(snapshot, ty) {
        let block = Pointee::Pointer(Box::new(Pointee::Void));
        return Ok(Some((
            Type::Pointer(Pointee::Pointer(Box::new(block))),
            Written::ReceivedHandles,
        )));
    }
    // An array of structs, as its block of them.
    if let Some(TypeKind::Array(element)) =
        snapshot.types.get(ty.0 as usize).map(|record| &record.kind)
        && let Some(record) = schema::copied(snapshot, *element)
    {
        return Ok(Some((
            Type::Pointer(Pointee::Pointer(Box::new(Pointee::Record(record)))),
            Written::ReceivedElements,
        )));
    }
    // An array of booleans, as its block of one-byte booleans, copied as a
    // struct array's elements are.
    if matches!(snapshot.types.get(ty.0 as usize).map(|record| &record.kind), Some(TypeKind::Array(element))
        if matches!(snapshot.types.get(element.0 as usize).map(|record| &record.kind), Some(TypeKind::Boolean)))
    {
        return Ok(Some((
            Type::Pointer(Pointee::Pointer(Box::new(Pointee::Scalar(Scalar::Bool8)))),
            Written::ReceivedElements,
        )));
    }
    // An array of strings, as its block of `HSTRING`s, which only the
    // runtime reads.
    if matches!(snapshot.types.get(ty.0 as usize).map(|record| &record.kind), Some(TypeKind::Array(element))
        if matches!(snapshot.types.get(element.0 as usize).map(|record| &record.kind), Some(TypeKind::String)))
    {
        let block = Pointee::Pointer(Box::new(Pointee::Void));
        return Ok(Some((
            Type::Pointer(Pointee::Pointer(Box::new(block))),
            Written::ReceivedStrings,
        )));
    }
    // A value or `null`, as the `IReference<T>` that holds it: the
    // reference's pointer, read after.
    if let Some(value) = referenced(snapshot, ty) {
        return Ok(Some((
            Type::Pointer(Pointee::Pointer(Box::new(Pointee::Void))),
            Written::Reference(value),
        )));
    }
    let (written, kind) = if string_encoding(snapshot, ty) == Some(Encoding::HString) {
        (Type::Pointer(Pointee::Void), Written::HString)
    } else if let Some(record) = schema::copied(snapshot, ty) {
        by_value_record_is_passable(name, &record, Direction::Returned)?;
        (Type::Record(record), Written::Copied)
    } else if boxable(snapshot, ty).is_some() {
        (Type::Pointer(Pointee::Void), Written::Boxed)
    } else {
        let declared = returned(snapshot, name, ty, abi)?;
        if declared.string.is_some() {
            return Err(format!(
                "foreign function `{name}` is `@ntsHresult` and returns a C `string`; a Windows Runtime string is `HString`"
            ));
        }
        if declared.program.is_some() || declared.owned {
            return Err(format!(
                "foreign function `{name}` is `@ntsHresult` and its result is `Declared`, `Owned` or a `CBool`, which a written result does not take"
            ));
        }
        match declared.result {
            // A Windows Runtime `boolean` is one byte, 0 or 1.
            Type::Bool => (Type::Scalar(Scalar::UInt8), Written::Bool),
            Type::Record(record) => {
                by_value_record_is_passable(name, &record, Direction::Returned)?;
                (Type::Record(record), Written::Record)
            }
            result => (result, Written::Value),
        }
    };
    let pointee = match written {
        Type::Void => return Ok(None),
        Type::Pointer(pointee) => Pointee::Pointer(Box::new(pointee)),
        Type::Scalar(scalar) => Pointee::Scalar(scalar),
        Type::Record(record) => Pointee::Record(record),
        _ => {
            return Err(format!(
                "foreign function `{name}` is `@ntsHresult` with a result written through a pointer as something other than a handle, a string, a C scalar or a record"
            ));
        }
    };
    Ok(Some((Type::Pointer(pointee), kind)))
}

/// The C element and the runtime's element kind of a typed array type, or
/// `None` for any other type: what a received array is copied as.
fn received_array(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<(Scalar, u32)> {
    let symbol = snapshot.types.get(ty.0 as usize)?.symbol?;
    let kind = super::builtin::typed_array_kind(
        snapshot
            .symbols
            .get(symbol.0 as usize)?
            .name
            .public_name()?,
    )?;
    let scalar = match kind.value_type() {
        HirType::Int {
            bits: 8,
            signed: true,
        } => Scalar::Int8,
        HirType::Int {
            bits: 8,
            signed: false,
        } => Scalar::UInt8,
        HirType::Int {
            bits: 16,
            signed: true,
        } => Scalar::Int16,
        HirType::Int {
            bits: 16,
            signed: false,
        } => Scalar::UInt16,
        HirType::Int {
            bits: 32,
            signed: true,
        } => Scalar::Int32,
        HirType::Int {
            bits: 32,
            signed: false,
        } => Scalar::UInt32,
        HirType::Float { bits: 32 } => Scalar::Float,
        HirType::Float { bits: 64 } => Scalar::Double,
        _ => return None,
    };
    Some((scalar, u32::from(kind)))
}

/// Whether `ty` is an array of Windows Runtime objects, each perhaps `null`:
/// what a `ReceiveArray` of interfaces is read into.
fn received_handles(snapshot: &SemanticSnapshot, ty: TypeId) -> bool {
    let Some(TypeKind::Array(element)) =
        snapshot.types.get(ty.0 as usize).map(|record| &record.kind)
    else {
        return false;
    };
    matches!(schema::pointer(snapshot, *element), Some(Pointee::Opaque(handle)) if handle.family == Family::Com)
}

/// What a foreign function hands back, read from its declared return type.
struct Returned {
    /// C's result type.
    result: Type,
    /// An `NSArray` read back as a TypeScript array.
    array: Option<Bridged>,
    /// An `NSDictionary` read back as a `Map<string, V>`.
    dictionary: Option<Bridged>,
    /// An `NSSet` read back as a `Set<T>`.
    set: Option<Bridged>,
    /// A string, or a `NULL`-terminated array of them, copied at the call.
    string: Option<ReturnedString>,
    /// `Owned<T>`: the reference comes with the handle.
    owned: bool,
    /// `Declared<T, D>`: the handle the program has where C declares `D`.
    program: Option<Type>,
}

fn returned(
    snapshot: &SemanticSnapshot,
    name: &str,
    ty: TypeId,
    abi: Option<&str>,
) -> Result<Returned, String> {
    let string = if abi.is_none() {
        returned_string(snapshot, ty)
    } else {
        None
    };
    let array = if abi.is_none() {
        returned_strings(snapshot, ty)
    } else {
        None
    };
    // `Erased<H>`, as C's `void *` -- `gtk_list_item_get_item` returns the
    // item GIR says is an object and C declares `gpointer` -- read back as the
    // `H` the program holds, which is `Declared`'s conversion with `void *`
    // for the declared type.
    let declared = match schema::erased_handle(snapshot, ty) {
        Some(handle) => Some((Type::Pointer(Pointee::Void), Type::Pointer(handle))),
        None => declared_result(snapshot, name, ty)?,
    };
    // Only an array of objects here: a `string[]` result is a C function's
    // NULL-terminated `char **` too, and is an `NSArray` only where the callee
    // turns out to be a message (`bridge_strings`).
    let bridged = if abi.is_none() {
        bridged_array(snapshot, ty).filter(|element| *element != Bridged::String)
    } else {
        None
    };
    if abi.is_none()
        && let Some(dictionary) = bridged_dictionary(snapshot, ty)
    {
        return Ok(Returned {
            result: Type::Pointer(Pointee::Opaque(Handle::objc("NSDictionary"))),
            array: None,
            dictionary: Some(dictionary),
            set: None,
            string: None,
            owned: false,
            program: None,
        });
    }
    if abi.is_none()
        && let Some(element) = bridged_set(snapshot, ty)
    {
        return Ok(Returned {
            result: Type::Pointer(Pointee::Opaque(Handle::objc("NSSet"))),
            array: None,
            dictionary: None,
            set: Some(element),
            string: None,
            owned: false,
            program: None,
        });
    }
    if bridged.is_some() {
        return Ok(Returned {
            result: Type::Pointer(Pointee::Opaque(Handle::objc("NSArray"))),
            array: bridged,
            dictionary: None,
            set: None,
            string: None,
            owned: false,
            program: None,
        });
    }
    let result = match (returned_text(array.is_some(), string.as_ref()), &declared) {
        (Some(text), _) => text,
        (None, Some((c, _))) => c.clone(),
        (None, None) => if abi == Some("managed") {
            managed_abi_type(snapshot, ty)
        } else {
            abi_type(snapshot, ty)
                .or_else(|| promised(snapshot, ty))
                .or_else(|| returned_closure(snapshot, ty))
        }
        .ok_or_else(|| no_abi_type(snapshot, ty, name, None))?,
    };
    Ok(Returned {
        result,
        array: None,
        dictionary: None,
        set: None,
        string: array
            .map(|nullable| ReturnedString {
                nullable,
                free: None,
                array: true,
                view: false,
            })
            .or(string),
        owned: owned_result(snapshot, name, ty)?,
        // A `CBool`'s integer, read back as a boolean.
        program: declared
            .map(|(_, program)| program)
            .or_else(|| int_bool(snapshot, ty).map(|_| Type::Bool)),
    })
}

/// Whether `ty` -- or its non-null half -- carries the optional brand
/// `property` (the checker's escaped name), as `Owned<T>` and `Consumed<T>` do.
fn branded(snapshot: &SemanticSnapshot, ty: TypeId, property: &str) -> bool {
    let kind = |id: TypeId| snapshot.types.get(id.0 as usize).map(|record| &record.kind);
    let ty = match kind(ty) {
        Some(TypeKind::Union(members)) => match members.as_slice() {
            [a, b] if matches!(kind(*a), Some(TypeKind::Null)) => *b,
            [a, b] if matches!(kind(*b), Some(TypeKind::Null)) => *a,
            _ => return false,
        },
        #[expect(
            clippy::match_same_arms,
            reason = "keep audited semantic type variants explicit"
        )]
        Some(TypeKind::NonPrimitive | TypeKind::UniqueSymbol) => ty,
        _ => ty,
    };
    let Some(TypeKind::Intersection(parts)) = kind(ty) else {
        return false;
    };
    parts.iter().any(|part| {
        matches!(kind(*part), Some(TypeKind::Object { properties })
            if matches!(properties.as_slice(), [p] if p.name.is_name(property.as_ref()) && p.optional && p.readonly))
    })
}

/// Whether a parameter is typed `Consumed<T>` -- GIR's
/// `transfer-ownership="full"` on an argument: the callee keeps the
/// reference it is given, so the caller hands one over rather than releasing
/// its own after the call.
///
/// # Errors
///
/// `Consumed` on a handle the program does not count: there is no reference
/// here to hand.
fn consumed(
    snapshot: &SemanticSnapshot,
    name: &str,
    parameter: &nts_semantic_schema::ParameterRecord,
    ty: &Type,
) -> Result<bool, String> {
    if !branded(snapshot, parameter.ty, "__c_consumed") {
        return Ok(false);
    }
    if !matches!(ty, Type::Pointer(pointee) if pointee.counting().is_some()) {
        return Err(format!(
            "foreign function `{name}` takes over `{}`, a handle the program does not count; declare its class with `GObjectClass`, not `Class`",
            parameter.name
        ));
    }
    Ok(true)
}

/// Whether a result is typed `Owned<T>` -- GIR's `transfer-ownership="full"`:
/// the caller has the reference, and takes no other.
///
/// # Errors
///
/// `Owned` on a handle the program does not count: a reference handed over
/// that nothing would ever drop.
fn owned_result(snapshot: &SemanticSnapshot, name: &str, ty: TypeId) -> Result<bool, String> {
    let owned = branded(snapshot, ty, "__c_owned");
    // `Owned<Erased<GObject>>`, a `gpointer` the caller owns: C's type is
    // `void *`, and the value is read back as the handle, so the handle's
    // family is what counts it.
    let counted = |pointee: &Pointee| pointee.counting().is_some();
    // And a boxed record the caller owns, which its box frees.
    if owned
        && !pointer(snapshot, ty).is_some_and(|pointee| counted(&pointee))
        && !schema::erased_handle(snapshot, ty).is_some_and(|pointee| counted(&pointee))
        && schema::boxed(snapshot, ty).is_none()
    {
        return Err(format!(
            "foreign function `{name}` hands back a reference the caller owns, as a handle the program does not count; declare its class with `GObjectClass`, not `Class`"
        ));
    }
    Ok(owned)
}

/// A result typed `Declared<T, D>`: C's type, a pointer to `D`, and the
/// program's, a pointer to `T`. `None` for any other result.
///
/// The claim is trusted: that `D` is an ancestor of `T` bounds its shape and
/// not its truth, and a C function returning a sibling of `T` would be read
/// as a `T`. What is refused is a `D` that is not an ancestor at all.
///
/// # Errors
///
/// `D` not a handle among `T`'s declared ancestors -- which includes an
/// interface `T` implements, since a handle's chain records its parents only.
fn declared_result(
    snapshot: &SemanticSnapshot,
    name: &str,
    ty: TypeId,
) -> Result<Option<(Type, Type)>, String> {
    let kind = |id: TypeId| snapshot.types.get(id.0 as usize).map(|record| &record.kind);
    // `Declared<T, D> | null`: the handle, which may be NULL like any other.
    let ty = match kind(ty) {
        Some(TypeKind::Union(members)) => match members.as_slice() {
            [a, b] if matches!(kind(*a), Some(TypeKind::Null)) => *b,
            [a, b] if matches!(kind(*b), Some(TypeKind::Null)) => *a,
            _ => return Ok(None),
        },
        #[expect(
            clippy::match_same_arms,
            reason = "keep audited semantic type variants explicit"
        )]
        Some(TypeKind::NonPrimitive | TypeKind::UniqueSymbol) => ty,
        _ => ty,
    };
    let Some(TypeKind::Intersection(parts)) = kind(ty) else {
        return Ok(None);
    };
    let declared = parts.iter().find_map(|part| match kind(*part) {
        Some(TypeKind::Object { properties }) => match properties.as_slice() {
            [property]
                if property.name.is_name("__c_declared")
                    && property.optional
                    && property.readonly =>
            {
                Some(property.ty)
            }
            _ => None,
        },
        #[expect(
            clippy::match_same_arms,
            reason = "keep audited semantic type variants explicit"
        )]
        Some(TypeKind::NonPrimitive | TypeKind::UniqueSymbol) => None,
        _ => None,
    });
    let Some(declared) = declared else {
        return Ok(None);
    };
    let declared = match kind(declared) {
        Some(TypeKind::Union(members)) => members
            .iter()
            .copied()
            .find(|m| !matches!(kind(*m), Some(TypeKind::Undefined))),
        #[expect(
            clippy::match_same_arms,
            reason = "keep audited semantic type variants explicit"
        )]
        Some(TypeKind::NonPrimitive | TypeKind::UniqueSymbol) => Some(declared),
        _ => Some(declared),
    };
    let handle = |pointee: Option<Pointee>| match pointee {
        Some(Pointee::Opaque(handle)) => Some(handle),
        _ => None,
    };
    let (Some(c), Some(program)) = (
        handle(declared.and_then(|d| pointer(snapshot, d))),
        handle(pointer(snapshot, ty)),
    ) else {
        return Err(format!(
            "foreign function `{name}` with a `Declared` result whose types are not both handles"
        ));
    };
    if !program.upcasts_to(&c) {
        return Err(format!(
            "foreign function `{name}` declares its result `{}` for a `{}`, which is not among its ancestors",
            c.tag, program.tag
        ));
    }
    Ok(Some((
        Type::Pointer(Pointee::Opaque(c)),
        Type::Pointer(Pointee::Opaque(program)),
    )))
}

/// The C type of an optional parameter `@ntsDefault` gives a value: its type
/// without the `undefined` that being optional adds. An integer needs one C
/// integer or boolean, in range; `null` needs a pointer whose type admits it.
fn defaulted(
    snapshot: &SemanticSnapshot,
    name: &str,
    parameter: &nts_semantic_schema::ParameterRecord,
    value: ParameterDefault,
) -> Result<Type, String> {
    let kind = |ty: TypeId| snapshot.types.get(ty.0 as usize).map(|record| &record.kind);
    let members = match kind(parameter.ty) {
        Some(TypeKind::Union(parts)) => parts.clone(),
        #[expect(
            clippy::match_same_arms,
            reason = "keep audited semantic type variants explicit"
        )]
        Some(TypeKind::NonPrimitive | TypeKind::UniqueSymbol) => vec![parameter.ty],
        _ => vec![parameter.ty],
    };
    let members: Vec<TypeId> = members
        .into_iter()
        .filter(|m| !matches!(kind(*m), Some(TypeKind::Undefined)))
        .collect();
    let nullable = members
        .iter()
        .any(|m| matches!(kind(*m), Some(TypeKind::Null)));
    let payload: Vec<TypeId> = members
        .into_iter()
        .filter(|m| !matches!(kind(*m), Some(TypeKind::Null)))
        .collect();
    let parameter = &parameter.name;
    // `boolean` is `true | false` to the checker, so it arrives here as two
    // literals once `undefined` is gone.
    let boolean =
        |m: &TypeId| matches!(kind(*m), Some(TypeKind::Literal(LiteralValue::Boolean(_))));
    // And a `CEnum` is its members, each `member & brand`.
    let ty = match payload.as_slice() {
        [one] => abi_type(snapshot, *one),
        [_, _] if payload.iter().all(boolean) => Some(Type::Bool),
        members => enum_members_scalar(snapshot, members)
            .or_else(|| int_bool_members(snapshot, members))
            .map(Type::Scalar),
    };
    match (value, ty) {
        (ParameterDefault::Int(value), Some(Type::Bool)) if !nullable => {
            if value == 0 || value == 1 {
                Ok(Type::Bool)
            } else {
                Err(format!(
                    "foreign function `{name}` @ntsDefault gives boolean `{parameter}` {value}, which is not 0 or 1"
                ))
            }
        }
        (ParameterDefault::Int(value), Some(Type::Scalar(scalar))) if !nullable => {
            match scalar.representation() {
                HirType::Int { bits, signed } => {
                    let (low, high) = if signed {
                        (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1)
                    } else {
                        (0, (1i128 << bits) - 1)
                    };
                    if (low..=high).contains(&i128::from(value)) {
                        Ok(Type::Scalar(scalar))
                    } else {
                        Err(format!(
                            "foreign function `{name}` @ntsDefault gives `{parameter}` {value}, outside its C type"
                        ))
                    }
                }
                _ => Err(format!(
                    "foreign function `{name}` @ntsDefault for floating-point `{parameter}`, which takes only an integer or null"
                )),
            }
        }
        (ParameterDefault::Null, Some(ty @ Type::Pointer(_))) if nullable => Ok(ty),
        (ParameterDefault::Int(_), _) => Err(format!(
            "foreign function `{name}` @ntsDefault gives `{parameter}` an integer, which only a C integer or boolean parameter takes"
        )),
        (ParameterDefault::Null, _) => Err(format!(
            "foreign function `{name}` @ntsDefault gives `{parameter}` null, which only a C pointer parameter admitting `null` takes"
        )),
    }
}

fn error_slot(
    snapshot: &SemanticSnapshot,
    name: &str,
    parameter: &nts_semantic_schema::ParameterRecord,
    converter: &str,
) -> Result<(Type, Role), String> {
    let members = match snapshot
        .types
        .get(parameter.ty.0 as usize)
        .map(|record| &record.kind)
    {
        Some(TypeKind::Union(parts)) => parts.clone(),
        #[expect(
            clippy::match_same_arms,
            reason = "keep audited semantic type variants explicit"
        )]
        Some(TypeKind::NonPrimitive | TypeKind::UniqueSymbol) => vec![parameter.ty],
        _ => vec![parameter.ty],
    };
    let Some(ty) = members
        .into_iter()
        .filter_map(|member| abi_type(snapshot, member))
        .find(|ty| matches!(ty, Type::Pointer(Pointee::Pointer(_))))
    else {
        return Err(format!(
            "foreign function `{name}` @ntsThrows parameter `{}` that is not a pointer to a pointer",
            parameter.name
        ));
    };
    if !is_c_identifier(converter) {
        return Err(format!(
            "foreign function `{name}` @ntsThrows converter `{converter}` that is not a C function name"
        ));
    }
    Ok((
        ty,
        Role::ErrorSlot {
            converter: converter.to_owned(),
        },
    ))
}

/// The parameters only the C convention has, each a type TypeScript spells
/// its own way: `None` for any other, which is read as a plain ABI type.
///
/// - **`object`**: C's `void *`, any native pointer at all -- what `gpointer`
///   means. TypeScript also lets a managed object through, and lowering
///   refuses one at the call.
/// - **`string`**, or a string literal type: `const char *`, converted at the
///   call. Only in the C convention: the managed one passes the string itself,
///   which is what `@ntsAbi managed` means.
/// - **`Closure<F>` / `ScopedClosure<F>` / `ErasedClosure<F, N>`**: the
///   callback C calls with the closure's context last, then the context, then
///   -- when C keeps it -- the function that releases it.
/// - **`CStrings<Q>`** or **`CBytes<Q>`**, optionally `Counted`: a `char **`
///   or a byte pointer, and its length
///   beside it when C takes one. `at` is the C index the first slot lands
///   in, which a length slot names its array by.
/// - A parameter `references` names (`@ntsReference`): a `T | null` as the
///   `IReference<T>` made for the call.
#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn c_parameter(
    snapshot: &SemanticSnapshot,
    name: &str,
    parameter: &nts_semantic_schema::ParameterRecord,
    (at, references): (usize, &[Reference]),
) -> Result<Option<Vec<(Type, Role)>>, String> {
    // A value or `null` a Windows Runtime call takes as an `IReference<T>`
    // (`@ntsReference`).
    if let Some(reference) = references
        .iter()
        .find(|reference| reference.parameter == parameter.name)
    {
        let value = referenced(snapshot, parameter.ty).ok_or_else(|| {
            format!("foreign function `{name}` @ntsReference parameter `{}` whose type is not a value or `null`", parameter.name)
        })?;
        let role = Role::Reference {
            iid: reference.iid.clone(),
            value,
            property_type: reference.property_type,
        };
        return Ok(Some(vec![(Type::Pointer(Pointee::Void), role)]));
    }
    // A struct the program holds as a plain object (`Copied<T>`), before the
    // labels an object type literal would otherwise be read as.
    if let Some(record) = schema::copied(snapshot, parameter.ty) {
        return Ok(Some(vec![(Type::Record(record), Role::Copied)]));
    }
    // Labels: one slot per property, in the order the literal declares them.
    if let Some(labels) = labels_of(snapshot, parameter.ty) {
        return labels
            .iter()
            .enumerate()
            .map(|(at, (key, ty))| {
                // A property crosses as a positional parameter of its type
                // would: an array Swift bridges, a string, or its C type.
                let (ty, inner) = if let Some(value) = bridged_dictionary(snapshot, *ty) {
                    (
                        Type::Pointer(Pointee::Opaque(Handle::objc("NSDictionary"))),
                        Role::NSDictionary(value),
                    )
                } else if let Some(element) = bridged_set(snapshot, *ty) {
                    (
                        Type::Pointer(Pointee::Opaque(Handle::objc("NSSet"))),
                        Role::NSSet(element),
                    )
                } else if let Some(element) = bridged_array(snapshot, *ty) {
                    (
                        Type::Pointer(Pointee::Opaque(Handle::objc("NSArray"))),
                        Role::NSArray(element),
                    )
                } else if let Some(encoding) = string_encoding(snapshot, *ty) {
                    (encoding.c_type(), Role::String(encoding))
                } else {
                    let ty = abi_type(snapshot, *ty)
                        .filter(|ty| *ty != Type::Void)
                        .ok_or_else(|| {
                            no_abi_type(
                                snapshot,
                                *ty,
                                name,
                                Some(&format!("{}.{key}", parameter.name)),
                            )
                        })?;
                    (ty, Role::Plain)
                };
                Ok((
                    ty,
                    Role::Label {
                        key: key.clone(),
                        last: at + 1 == labels.len(),
                        inner: Box::new(inner),
                    },
                ))
            })
            .collect::<Result<Vec<_>, String>>()
            .map(Some);
    }
    if let Some(value) = bridged_dictionary(snapshot, parameter.ty) {
        return Ok(Some(vec![(
            Type::Pointer(Pointee::Opaque(Handle::objc("NSDictionary"))),
            Role::NSDictionary(value),
        )]));
    }
    if let Some(element) = bridged_set(snapshot, parameter.ty) {
        return Ok(Some(vec![(
            Type::Pointer(Pointee::Opaque(Handle::objc("NSSet"))),
            Role::NSSet(element),
        )]));
    }
    if let Some(element) = bridged_array(snapshot, parameter.ty) {
        return Ok(Some(vec![(
            Type::Pointer(Pointee::Opaque(Handle::objc("NSArray"))),
            Role::NSArray(element),
        )]));
    }
    if let Some(array) = native_array(snapshot, parameter.ty) {
        return array_slots(snapshot, name, &parameter.name, &array, at).map(Some);
    }
    if let Some(object) = boxable(snapshot, parameter.ty) {
        return Ok(Some(vec![(object, Role::Box)]));
    }
    if is_object_pointer(snapshot, parameter.ty) {
        return Ok(Some(vec![(Type::Pointer(Pointee::Void), Role::Plain)]));
    }
    if let Some(encoding) = string_encoding(snapshot, parameter.ty) {
        return Ok(Some(vec![(encoding.c_type(), Role::String(encoding))]));
    }
    if is_string_literal(snapshot, parameter.ty) {
        return Ok(Some(vec![(
            Encoding::Utf8.c_type(),
            Role::String(Encoding::Utf8),
        )]));
    }
    match closure(snapshot, parameter.ty) {
        Some((function, kind)) => {
            closure_slots(snapshot, name, &parameter.name, function, kind).map(Some)
        }
        None => Ok(None),
    }
}

/// The slot an `Inspectable` parameter passes (`Role::Box`): a union of one
/// Windows Runtime object type with a string, a number or a boolean, and
/// perhaps `null` or `undefined`. Typed `void *`, as a queried interface is:
/// the box is the call's alone, given back after it, and a counted type would
/// have the ownership pass release it a second time.
fn boxable(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<Type> {
    let kind = |id: TypeId| snapshot.types.get(id.0 as usize).map(|record| &record.kind);
    let TypeKind::Union(members) = kind(ty)? else {
        return None;
    };
    let mut object = None;
    let mut primitive = false;
    for member in members {
        match kind(*member)? {
            TypeKind::String
            | TypeKind::Number
            | TypeKind::Boolean
            | TypeKind::Literal(LiteralValue::Boolean(_)) => primitive = true,
            TypeKind::Null | TypeKind::Undefined => {}
            // An array of strings, which the runtime boxes as an
            // `IPropertyValue` of `HSTRING`s and unboxes back into one.
            TypeKind::Array(element) if matches!(kind(*element), Some(TypeKind::String)) => {}
            // A numeric typed array, which the runtime boxes as an
            // `IPropertyValue` of the array (`nts_winrt_box`) and unboxes back
            // into one -- except an `Int8Array`, which no `PropertyType` holds.
            _ if received_array(snapshot, *member)
                .is_some_and(|(scalar, _)| scalar != Scalar::Int8) => {}
            _ => match abi_type(snapshot, *member)? {
                Type::Pointer(Pointee::Opaque(handle))
                    if handle.family == Family::Com && object.is_none() =>
                {
                    object = Some(Type::Pointer(Pointee::Void));
                }
                _ => return None,
            },
        }
    }
    object.filter(|_| primitive)
}

/// A set Swift bridges as `Set<T>` (`Role::NSSet`): a `Set<T>` of objects
/// of a class a binding declares, or of strings. `null` is a nil set.
fn bridged_set(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<Bridged> {
    let kind = |id: TypeId| snapshot.types.get(id.0 as usize).map(|record| &record.kind);
    let ty = match kind(ty)? {
        TypeKind::Union(members) => match members.as_slice() {
            [a, b] if matches!(kind(*a), Some(TypeKind::Null)) => *b,
            [a, b] if matches!(kind(*b), Some(TypeKind::Null)) => *a,
            _ => return None,
        },
        #[expect(
            clippy::match_same_arms,
            reason = "keep audited semantic type variants explicit"
        )]
        TypeKind::NonPrimitive | TypeKind::UniqueSymbol => ty,
        _ => ty,
    };
    let symbol = snapshot.types.get(ty.0 as usize)?.symbol?;
    if !matches!(
        snapshot
            .symbols
            .get(symbol.0 as usize)?
            .name
            .public_name()?,
        "Set" | "ReadonlySet"
    ) {
        return None;
    }
    let element = *snapshot.type_arguments.get(&ty)?.first()?;
    if matches!(kind(element)?, TypeKind::String) {
        return Some(Bridged::String);
    }
    match pointer(snapshot, element)? {
        Pointee::Opaque(handle) if handle.family == Family::Objc => {
            Some(Bridged::Object(Pointee::Opaque(handle)))
        }
        _ => None,
    }
}

/// A dictionary Swift bridges as `[String: V]` (`Role::NSDictionary`): a
/// `Map<string, V>` whose values are objects of a class a binding declares,
/// or strings. `null` is a nil dictionary.
fn bridged_dictionary(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<Bridged> {
    let kind = |id: TypeId| snapshot.types.get(id.0 as usize).map(|record| &record.kind);
    let ty = match kind(ty)? {
        TypeKind::Union(members) => match members.as_slice() {
            [a, b] if matches!(kind(*a), Some(TypeKind::Null)) => *b,
            [a, b] if matches!(kind(*b), Some(TypeKind::Null)) => *a,
            _ => return None,
        },
        #[expect(
            clippy::match_same_arms,
            reason = "keep audited semantic type variants explicit"
        )]
        TypeKind::NonPrimitive | TypeKind::UniqueSymbol => ty,
        _ => ty,
    };
    let symbol = snapshot.types.get(ty.0 as usize)?.symbol?;
    if !matches!(
        snapshot
            .symbols
            .get(symbol.0 as usize)?
            .name
            .public_name()?,
        "Map" | "ReadonlyMap"
    ) {
        return None;
    }
    let arguments = snapshot.type_arguments.get(&ty)?;
    let (key, value) = (*arguments.first()?, *arguments.get(1)?);
    if !matches!(kind(key)?, TypeKind::String) {
        return None;
    }
    if matches!(kind(value)?, TypeKind::String) {
        return Some(Bridged::String);
    }
    match pointer(snapshot, value)? {
        Pointee::Opaque(handle) if handle.family == Family::Objc => {
            Some(Bridged::Object(Pointee::Opaque(handle)))
        }
        _ => None,
    }
}

/// An array Swift bridges as `[T]` (`Role::NSArray`, `Function::returns_array`):
/// a `T[]` of a class a binding declares, or a `string[]`. Only a message
/// takes or returns one; a C function given one is refused where its callee is
/// built. An element that may be null is not one: an `NSArray` holds no nil.
/// The array itself may be: `T[] | null` is Swift's `[T]?`, whose `null` is a
/// nil `NSArray` both ways.
fn bridged_array(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<Bridged> {
    let kind = |id: TypeId| snapshot.types.get(id.0 as usize).map(|record| &record.kind);
    let ty = match kind(ty)? {
        TypeKind::Union(members) => match members.as_slice() {
            [a, b] if matches!(kind(*a), Some(TypeKind::Null)) => *b,
            [a, b] if matches!(kind(*b), Some(TypeKind::Null)) => *a,
            _ => return None,
        },
        #[expect(
            clippy::match_same_arms,
            reason = "keep audited semantic type variants explicit"
        )]
        TypeKind::NonPrimitive | TypeKind::UniqueSymbol => ty,
        _ => ty,
    };
    let TypeKind::Array(element) = *kind(ty)? else {
        return None;
    };
    if matches!(
        snapshot.types.get(element.0 as usize)?.kind,
        TypeKind::String
    ) {
        return Some(Bridged::String);
    }
    match pointer(snapshot, element)? {
        Pointee::Opaque(handle) if handle.family == Family::Objc => {
            Some(Bridged::Object(Pointee::Opaque(handle)))
        }
        _ => None,
    }
}

/// Whether a declared parameter is a TypeScript `string`, or `string | null`.
///
/// Both lower to a string reference, `null` as the null one -- checked with
/// `nts hir`, not assumed: `string | null` is `managed<str>` and its `null`
/// is `const null : managed<str>`. The conversion maps a null string to a null
/// `const char *`, which is what C's "nullable" means. `string | undefined` is
/// not the same: two absences make it an erased value, which is not the
/// `NtsString *` the conversion reads, so it is left refused.
pub(crate) fn is_string(snapshot: &SemanticSnapshot, ty: TypeId) -> bool {
    string_encoding(snapshot, ty) == Some(Encoding::Utf8)
}

/// One half of a `CBool` as a value (`true & brand`): exactly a boolean at
/// run time, since the brand is optional and never exists. Two parts, a
/// boolean literal and an object whose only property is the optional,
/// readonly `__c_bool`.
pub(crate) fn is_branded_bool(snapshot: &SemanticSnapshot, ty: TypeId) -> bool {
    let kind = |id: TypeId| snapshot.types.get(id.0 as usize).map(|record| &record.kind);
    match kind(ty) {
        Some(TypeKind::Intersection(parts)) => {
            let [a, b] = parts.as_slice() else {
                return false;
            };
            let literal =
                |id: TypeId| matches!(kind(id), Some(TypeKind::Literal(LiteralValue::Boolean(_))));
            let brand = |id: TypeId| {
                matches!(kind(id), Some(TypeKind::Object { properties })
                    if matches!(properties.as_slice(), [p] if p.name.is_name("__c_bool") && p.optional && p.readonly
                        && declared_in(snapshot, p, TYPES_MODULE)))
            };
            (literal(*a) && brand(*b)) || (literal(*b) && brand(*a))
        }
        _ => false,
    }
}

/// A `string` with an optional C-boundary brand (`Utf16String`): an
/// intersection whose value is exactly a string.
///
/// **Exactly** that: two parts, `string` and an object whose only property is
/// the optional, readonly `__c_utf16` marker. A required property, or any
/// other one -- `string & { real: number }` -- is a value with a layout, and
/// is not this.
pub(crate) fn is_branded_string(snapshot: &SemanticSnapshot, ty: TypeId) -> bool {
    matches!(
        snapshot.types.get(ty.0 as usize).map(|record| &record.kind),
        Some(TypeKind::Intersection(_))
    ) && string_encoding(snapshot, ty).is_some()
}

/// How a `string` parameter crosses, or `None` for anything that is not one:
/// `string` as UTF-8 and `Utf16String` -- `string` with the optional
/// `__c_utf16` brand -- as UTF-16, either one optionally `| null`.
pub(crate) fn string_encoding(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<Encoding> {
    let kind = |id: TypeId| snapshot.types.get(id.0 as usize).map(|record| &record.kind);
    match kind(ty)? {
        // A template literal type is a set of strings, and crosses as one.
        TypeKind::String | TypeKind::TemplateLiteral { .. } => Some(Encoding::Utf8),
        TypeKind::Intersection(parts) => {
            let [a, b] = parts.as_slice() else {
                return None;
            };
            let (text, brand) = if matches!(kind(*a), Some(TypeKind::String)) {
                (a, b)
            } else {
                (b, a)
            };
            if !matches!(kind(*text), Some(TypeKind::String)) {
                return None;
            }
            let TypeKind::Object { properties } = kind(*brand)? else {
                return None;
            };
            match properties.as_slice() {
                [property]
                    if property.name.is_name("__c_utf16")
                        && property.optional
                        && property.readonly =>
                {
                    Some(Encoding::Utf16)
                }
                [property]
                    if property.name.is_name("__c_hstring")
                        && property.optional
                        && property.readonly =>
                {
                    Some(Encoding::HString)
                }
                [property]
                    if property.name.is_name("__c_view")
                        && property.optional
                        && property.readonly =>
                {
                    Some(Encoding::View)
                }
                // `CString`: UTF-8 said out loud, where a plain `string` would
                // be an `NSString` -- in an Objective-C message.
                [property]
                    if property.name.is_name("__c_utf8")
                        && property.optional
                        && property.readonly =>
                {
                    Some(Encoding::Utf8)
                }
                // `BridgedString`: a string an `NSString *` carries, which
                // the call bridges (`bridge_strings`); read here as the text
                // it is.
                [property]
                    if property.name.is_name("__objc_nsstring")
                        && property.optional
                        && property.readonly =>
                {
                    Some(Encoding::Utf8)
                }
                _ => None,
            }
        }
        TypeKind::Union(parts) => {
            let [a, b] = parts.as_slice() else {
                return None;
            };
            let payload = if matches!(kind(*a), Some(TypeKind::Null)) {
                *b
            } else if matches!(kind(*b), Some(TypeKind::Null)) {
                *a
            } else {
                return None;
            };
            string_encoding(snapshot, payload)
        }
        _ => None,
    }
}

/// A string literal type, `"clicked"`: a parameter whose only value is that
/// text, which a binding uses to pin an argument C reads as a name. It crosses
/// as any `string` does; a return is never one, since C cannot promise it.
///
/// A template literal type is one too, and a union of them: a detailed
/// signal's name, `"notify"` or the template literal `notify::${string}`, is a
/// set of texts C reads as a name, whichever the program writes.
fn is_string_literal(snapshot: &SemanticSnapshot, ty: TypeId) -> bool {
    match snapshot.types.get(ty.0 as usize).map(|record| &record.kind) {
        Some(TypeKind::Literal(LiteralValue::String(_)) | TypeKind::TemplateLiteral { .. }) => true,
        Some(TypeKind::Union(parts)) => parts.iter().all(|part| {
            matches!(
                snapshot
                    .types
                    .get(part.0 as usize)
                    .map(|record| &record.kind),
                Some(TypeKind::Literal(LiteralValue::String(_)) | TypeKind::TemplateLiteral { .. })
            )
        }),
        #[expect(
            clippy::match_same_arms,
            reason = "keep audited semantic type variants explicit"
        )]
        Some(TypeKind::NonPrimitive | TypeKind::UniqueSymbol) => false,
        _ => false,
    }
}

/// The element type of a rest parameter, which is the type of each argument
/// past the declared ones.
///
/// Two of the refusals here are **unreachable from TypeScript source, and
/// checked before the native switch**: tsgo reported `TS1014 A rest parameter must be last` and
/// `TS2370 A rest parameter must be of an array type` before this is asked.
/// They stay because the input is a snapshot rather than the source, and a
/// malformed one should be refused and not laid out. They are not controls --
/// nothing written in TypeScript can make either fire.
fn rest_element(
    snapshot: &SemanticSnapshot,
    name: &str,
    parameter: &nts_semantic_schema::ParameterRecord,
    at: usize,
    signature: &nts_semantic_schema::SignatureRecord,
) -> Result<TypeId, String> {
    if at + 1 != signature.parameters.len() {
        return Err(format!(
            "foreign function `{name}` with a rest parameter that is not last"
        ));
    }
    let Some(TypeKind::Array(element)) = snapshot
        .types
        .get(parameter.ty.0 as usize)
        .map(|record| &record.kind)
    else {
        return Err(format!(
            "foreign function `{name}` rest parameter `{}` is not an array type",
            parameter.name
        ));
    };
    Ok(*element)
}

/// Whether a variadic tail of this type is what the callee actually receives.
fn variadic_tail_is_passable(name: &str, ty: &Type, no_fixed: bool) -> Result<(), String> {
    // C11 6.7.6.3p5: `...` must follow at least one named parameter. `int f(...)`
    // is not a prototype this can emit, and a declaration with nothing before
    // the rest parameter is one no header has.
    if no_fixed {
        return Err(format!(
            "foreign function `{name}` is variadic with no declared parameter before `...`"
        ));
    }
    // C promotes a variadic argument narrower than `int`, and a `float` to
    // `double`, before the callee ever sees it. A type that would be promoted
    // therefore describes something other than what is passed, and the two
    // backends would have to agree about a conversion neither declaration
    // mentions. Refused with the promoted type named, which is what the binding
    // should say.
    if matches!(ty, Type::Record(_)) {
        return Err(format!(
            "foreign function `{name}` passes records by value through `...`, which C cannot say how to"
        ));
    }
    if let Some(promoted) = ty.promoted_for_variadic() {
        return Err(format!(
            "foreign function `{name}` variadic tail is `{}`, which C promotes to `{}` before the callee sees it; declare `{}`",
            ty.c_type(),
            promoted.c_type(),
            promoted.c_type()
        ));
    }
    Ok(())
}

impl Type {
    /// What C's default argument promotions turn this into, when they change it.
    ///
    /// `None` means it is already its own promoted form and passes as declared.
    /// The promotions (C11 6.5.2.2p6) apply to every argument past a prototype's
    /// last declared parameter: anything with integer rank below `int` becomes
    /// `int` or `unsigned int`, and a `float` becomes a `double`. A declaration
    /// naming one of those describes something other than what is passed.
    #[must_use]
    pub fn promoted_for_variadic(&self) -> Option<Self> {
        let Self::Scalar(scalar) = self else {
            return None;
        };
        Some(Self::Scalar(match scalar {
            // Every value of these fits in an `int`, signed or not, so C11
            // 6.3.1.1p2 promotes all of them to the signed one.
            Scalar::Char | Scalar::Int8 | Scalar::UInt8 | Scalar::Int16 | Scalar::UInt16 => {
                Scalar::Int
            }
            Scalar::Float => Scalar::Double,
            _ => return None,
        }))
    }

    fn same_abi(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Managed(_), Self::Managed(_)) => self.c_type() == other.c_type(),
            // Its representation is a pointer to it, which a `Ptr<T>` shares:
            // compared that way, `f(r: NSRect)` and `f(r: NSRect *)` agree.
            (Self::Record(a), Self::Record(b)) => a == b,
            (Self::Record(_), _) | (_, Self::Record(_)) => false,
            _ => self.representation() == other.representation(),
        }
    }
}

/// The C ABI a native target lays storage out and passes scalars by, as a
/// row of data (`docs/records/notebooks/scalar-numbers.md`, 2c): the calling convention, and
/// what the target's C makes of its own types.
///
/// **A backend fact, not a lowering one.** HIR is shared by every target a
/// program is built for, so lowering never asks which row it is: a `c_long`
/// is an exact `i64` value in HIR everywhere, and only the slot C reads it
/// from is narrower on Windows ([`Scalar::abi`]). Each backend is handed its
/// target's row and resolves sizes, offsets and the boundary conversions from
/// it; the strict check is handed every row the product is built for.
///
/// There is no default, and that is the point: every function taking one
/// takes it as a required argument, so a caller cannot get the wrong ABI by
/// forgetting to pass it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NativeAbi {
    /// How values cross a call, and how bit-fields are placed.
    pub convention: PlatformConvention,
    /// Whether plain `char` is signed: it is on x86-64 everywhere and on
    /// Apple's arm64, and is not on Linux's and Android's arm64 (AAPCS64).
    pub char_signed: bool,
    /// `long`'s width in bits: 64 under LP64, 32 under Windows' LLP64.
    /// `long long`, pointers, `size_t` and `ptrdiff_t` are 64 on every row.
    pub long_bits: u8,
}

/// How a target's C passes values and places bit-fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlatformConvention {
    /// System V's placement rules: Linux, Android, macOS, iOS.
    SysV,
    /// Windows on `x86_64` and arm64, mingw and MSVC alike.
    ///
    /// **What this names is the MS conventions this compiler implements, and
    /// no more.** Bit-fields use the MS placement rules, which this compiler
    /// does not implement, so a record holding one has no layout.
    ///
    /// **Argument classification and aggregate passing are not in it**, and
    /// they differ between the two arches: AAPCS64 on arm64 Windows, the MS
    /// x64 convention on `x86_64`. Nothing here passes an aggregate by value
    /// on arm64 Windows yet. The first rule that does must split this by
    /// arch, not take `x86_64`'s answer for arm64 by reaching for `Win64`.
    Win64,
}

impl NativeAbi {
    /// LP64 with a signed `char`: x86-64 Linux and Android, and macOS and
    /// iOS on both arches.
    pub const LP64: Self = Self {
        convention: PlatformConvention::SysV,
        char_signed: true,
        long_bits: 64,
    };
    /// LP64 with an unsigned `char`: arm64 Linux and Android.
    pub const LP64_UNSIGNED_CHAR: Self = Self {
        convention: PlatformConvention::SysV,
        char_signed: false,
        long_bits: 64,
    };
    /// LLP64: Windows. `long` is 32 bits.
    pub const LLP64: Self = Self {
        convention: PlatformConvention::Win64,
        char_signed: true,
        long_bits: 32,
    };
    /// Every row: what C may hand a program in, wherever it runs.
    pub const ALL: &[Self] = &[Self::LP64, Self::LP64_UNSIGNED_CHAR, Self::LLP64];

    /// **The ABI a target-independent stage bounds sizes with.** Lowering
    /// refuses stack storage over a limit before it knows the target.
    ///
    /// LP64 is an upper bound on every supported target's layout. Windows
    /// narrows `long` from 8 bytes to 4 and relaxes its alignment from 8 to 4
    /// at the same time, and narrowing a member together with its alignment
    /// cannot enlarge the record holding it: `{char; long}` goes from size 16
    /// and align 8 to size 8 and align 4. `long` is the only scalar whose size
    /// differs between the rows, and it only shrinks; `char`'s signedness
    /// changes no size.
    ///
    /// **So the imprecision falls one way.** A limit checked at this ABI can
    /// refuse a program that would have fit on Windows. It can never accept
    /// one that does not. A surprising refusal on Windows near a limit is this
    /// documented cost, not a bug.
    pub const BOUND: Self = Self::LP64;

    /// The row of `os` on `arch` (the config's names: `linux`, `android`,
    /// `macos`, `ios`, `windows`; `x86_64`, `aarch64`).
    #[must_use]
    pub fn of(os: &str, arch: &str) -> Self {
        match (os, arch) {
            ("windows", _) => Self::LLP64,
            ("linux" | "android", "aarch64" | "arm64") => Self::LP64_UNSIGNED_CHAR,
            _ => Self::LP64,
        }
    }
}

/// The rows a program is built for: a set of [`NativeAbi::ALL`]'s.
///
/// **Every row unless a build names its own.** That is the sound assumption
/// where nothing has: a store must fit on every row and a read is what any
/// row's C may hand in. A set that defaulted to empty would make every range
/// vanish, and an absent range reads as "nothing to check".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Targets(u8);

impl Default for Targets {
    fn default() -> Self {
        Self::ALL
    }
}

impl Targets {
    /// Every row nts supports.
    #[allow(clippy::cast_possible_truncation)]
    pub const ALL: Self = Self(((1u32 << NativeAbi::ALL.len()) - 1) as u8);

    /// The set of `abis`; every row for none, since a build always has a
    /// target and a caller naming none has not said.
    #[must_use]
    pub fn of(abis: &[NativeAbi]) -> Self {
        let bits = abis
            .iter()
            .filter_map(|abi| NativeAbi::ALL.iter().position(|row| row == abi))
            .fold(0u8, |bits, at| bits | (1 << at));
        if bits == 0 { Self::ALL } else { Self(bits) }
    }

    /// One row.
    #[must_use]
    pub fn only(abi: NativeAbi) -> Self {
        Self::of(&[abi])
    }

    /// The rows, in [`NativeAbi::ALL`]'s order.
    pub fn rows(self) -> impl Iterator<Item = NativeAbi> {
        NativeAbi::ALL
            .iter()
            .enumerate()
            .filter(move |(at, _)| self.0 & (1 << at) != 0)
            .map(|(_, abi)| *abi)
    }
}

/// C scalars whose widths are fixed on the native targets supported by nts.
/// Keep C spelling separate from the register type: it is the declaration's
/// contract, not an integer width inferred from a particular argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Scalar {
    /// C's `char`, which is a **third** type: distinct from both `signed char`
    /// and `unsigned char` however it happens to be signed on a target. A
    /// `char[65]` member described as `uint8_t[65]` has the same size, the same
    /// alignment and the same offsets, and is a different type -- which is
    /// exactly what the witness caught when `struct utsname` was first written
    /// with `Uint8`.
    Char,
    Int,
    UInt,
    Int8,
    UInt8,
    Int16,
    UInt16,
    Int32,
    UInt32,
    Int64,
    UInt64,
    Long,
    ULong,
    /// C's `long` where it is 32 bits: Win64 (LLP64). A `number` in
    /// TypeScript, for Windows APIs, which are built on `LONG` and `DWORD`;
    /// portable code keeps `Long`, which is exact on every target. A backend
    /// whose `long` is 64 bits refuses it (`abi::unavailable_scalars`).
    Long32,
    ULong32,
    Size,
    Ptrdiff,
    /// `uintptr_t`: a pointer's bits, what `c:memory`'s `pointerBits` answers.
    UIntPtr,
    Float,
    Double,
    /// A Windows Runtime `boolean` held in a struct: one byte, 0 or 1, and a
    /// boolean to the program -- read as one, written as 0 or 1. Spelled
    /// `CBool<Uint8>` as a field (`CorePhysicalKeyStatus.IsExtendedKey`).
    Bool8,
}

/// Every name `@nts/scalars` exports (`runtime/native/scalars.d.ts`), which is
/// where a program and every binding generator import them from; everything
/// else a binding names -- `Ptr`, `Struct`, `Opaque` -- is `c:types`'s.
pub const SCALARS: &[&str] = &[
    "Int8",
    "Uint8",
    "Int16",
    "Uint16",
    "Int32",
    "Uint32",
    "BigInt64",
    "BigUint64",
    "Float32",
    "Float64",
    "c_char",
    "c_int",
    "c_uint",
    "c_long",
    "c_ulong",
    "c_long32",
    "c_ulong32",
    "c_size_t",
    "c_ptrdiff_t",
    "c_uintptr_t",
    "AsNumber",
];

/// How a binding spells the kind `name` handed to a program as a number: the
/// kind itself where a number carries it, and `AsNumber<name>` where a bigint
/// does -- a size, a length, a handler id.
#[must_use]
pub fn as_number(name: &str) -> String {
    let wide = Scalar::from_label(&format!("__{name}")).is_some_and(Scalar::needs_exact_integer);
    if wide {
        format!("AsNumber<{name}>")
    } else {
        name.to_owned()
    }
}

/// The library of scalar kinds, `runtime/native/scalars.d.ts`.
pub const SCALARS_MODULE: &str = "@nts/scalars";

/// The memory vocabulary (`Ptr`, `Struct`, `Opaque` ...), declared by
/// `runtime/native/libc.d.ts`, which references the scalar library.
pub const TYPES_MODULE: &str = "c:types";

/// The module a binding imports one of its vocabulary's names from.
#[must_use]
pub fn vocabulary_module(name: &str) -> &'static str {
    if SCALARS.contains(&name) {
        SCALARS_MODULE
    } else {
        TYPES_MODULE
    }
}

impl Scalar {
    /// The kind `@nts/scalars` names by a label, `__Int32` or `__c_long`.
    #[must_use]
    pub fn from_label(name: &str) -> Option<Self> {
        Some(match name {
            "__Int8" => Self::Int8,
            "__Uint8" => Self::UInt8,
            "__Int16" => Self::Int16,
            "__Uint16" => Self::UInt16,
            "__Int32" => Self::Int32,
            "__Uint32" => Self::UInt32,
            "__BigInt64" => Self::Int64,
            "__BigUint64" => Self::UInt64,
            "__Float32" => Self::Float,
            "__Float64" => Self::Double,
            "__c_char" => Self::Char,
            "__c_int" => Self::Int,
            "__c_uint" => Self::UInt,
            "__c_long" => Self::Long,
            "__c_ulong" => Self::ULong,
            "__c_long32" => Self::Long32,
            "__c_ulong32" => Self::ULong32,
            "__c_size_t" => Self::Size,
            "__c_ptrdiff_t" => Self::Ptrdiff,
            "__c_uintptr_t" => Self::UIntPtr,
            _ => return None,
        })
    }

    /// Every value an integer kind has on any row nts supports: what a read
    /// of it is where nothing names the build's targets, and the range two
    /// kinds are compared by. `None` for a floating-point kind and a boolean.
    #[must_use]
    pub fn integer_range(self) -> Option<(i128, i128)> {
        self.reach_on(Targets::ALL)
    }

    /// Every value the kind has on some one of `targets`: what C may hand the
    /// program there, and so what a read of the kind is. From the rows' own
    /// types ([`Self::abi`]), so the two can't disagree: a `char` built for
    /// x86-64 and arm64 Linux is -128..255.
    #[must_use]
    pub fn reach_on(self, targets: Targets) -> Option<(i128, i128)> {
        targets
            .rows()
            .map(|abi| int_range(&self.abi(abi)))
            .reduce(|a, b| Some((a?.0.min(b?.0), a?.1.max(b?.1))))?
    }

    /// The values that fit the kind on every one of `targets`: what a store
    /// into it must be proven within (`docs/records/notebooks/scalar-numbers.md`, S6). A `long`
    /// for Linux and Windows takes what 32 bits do, a `char` for x86-64 and
    /// arm64 Linux 0..127. `None` for a floating-point kind and a boolean.
    #[must_use]
    pub fn range_on(self, targets: Targets) -> Option<(i128, i128)> {
        targets
            .rows()
            .map(|abi| int_range(&self.abi(abi)))
            .reduce(|a, b| Some((a?.0.max(b?.0), a?.1.min(b?.1))))?
    }

    /// The narrowest integer holding the kind's values on every one of
    /// `targets` ([`Self::range_on`]), the same on each: the width a root's
    /// parameter crosses at. A floating-point kind's own type.
    #[must_use]
    pub fn width_on(self, targets: Targets) -> HirType {
        let Some((lo, hi)) = self.range_on(targets) else {
            return self.representation();
        };
        let signed = lo < 0;
        [8, 16, 32, 64]
            .into_iter()
            .map(|bits| HirType::Int { bits, signed })
            .find(|ty| int_range(ty).is_some_and(|(least, most)| least <= lo && hi <= most))
            .unwrap_or_else(|| self.representation())
    }

    /// What every value of the kind is on `targets`, as the range analysis
    /// states it: an integer kind's reach ([`Self::reach_on`]), whole, never
    /// NaN and never `-0`; anything for a float kind, which holds infinities,
    /// NaN and `-0` too.
    ///
    /// A fact only where every store into the slot was proven to fit
    /// (`docs/records/notebooks/scalar-numbers.md`, Q1), or where C made the value.
    #[must_use]
    pub fn facts_on(self, targets: Targets) -> super::facts::Facts {
        #[allow(clippy::cast_precision_loss)]
        self.reach_on(targets)
            .map_or(super::facts::Facts::TOP, |(lo, hi)| {
                super::facts::Facts::new(lo as f64, hi as f64, true, false, false)
            })
    }

    /// The kind's type in HIR: one holding every value any target's C gives
    /// it ([`NativeAbi::ALL`]), so it is the same on every target (S6). A
    /// `long` is `i64` though Windows' is 32 bits, and a `char` is `i16`,
    /// the narrowest type holding both -128 and 255. A backend crosses at
    /// its own target's type, [`Self::abi`].
    #[must_use]
    pub const fn representation(self) -> HirType {
        match self {
            Self::Int | Self::Int32 | Self::Long32 => HirType::Int {
                bits: 32,
                signed: true,
            },
            Self::UInt | Self::UInt32 | Self::ULong32 => HirType::Int {
                bits: 32,
                signed: false,
            },
            Self::Int8 => HirType::Int {
                bits: 8,
                signed: true,
            },
            Self::UInt8 => HirType::Int {
                bits: 8,
                signed: false,
            },
            // A `char` as `i16`: the narrowest type holding both -128 and 255.
            Self::Char | Self::Int16 => HirType::Int {
                bits: 16,
                signed: true,
            },
            Self::UInt16 => HirType::Int {
                bits: 16,
                signed: false,
            },
            Self::Int64 | Self::Long | Self::Ptrdiff => HirType::Int {
                bits: 64,
                signed: true,
            },
            Self::UInt64 | Self::ULong | Self::Size | Self::UIntPtr => HirType::Int {
                bits: 64,
                signed: false,
            },
            Self::Float => HirType::Float { bits: 32 },
            Self::Double => HirType::NUMBER,
            Self::Bool8 => HirType::Bool,
        }
    }

    #[must_use]
    pub const fn c_type(self) -> &'static str {
        match self {
            Self::Char => "char",
            Self::Int => "int",
            Self::UInt => "unsigned int",
            Self::Int8 => "int8_t",
            // A one-byte boolean is its byte, for the layout's sake.
            Self::UInt8 | Self::Bool8 => "uint8_t",
            Self::Int16 => "int16_t",
            Self::UInt16 => "uint16_t",
            Self::Int32 => "int32_t",
            Self::UInt32 => "uint32_t",
            Self::Int64 => "int64_t",
            Self::UInt64 => "uint64_t",
            Self::Long | Self::Long32 => "long",
            Self::ULong | Self::ULong32 => "unsigned long",
            Self::Size => "size_t",
            Self::Ptrdiff => "ptrdiff_t",
            Self::UIntPtr => "uintptr_t",
            Self::Float => "float",
            Self::Double => "double",
        }
    }
}

/// Recognize the reserved native brand shape itself, not the name of a type
/// alias somebody happened to intern elsewhere. An arbitrary primitive/object
/// intersection does not acquire a representation through this function.
impl Scalar {
    /// The slot C reads this scalar from, on `abi`: the storage and register
    /// type, read off the row.
    ///
    /// `representation` is the value's type in HIR, which is the same on every
    /// target. This differs from it only for C's own types whose width or
    /// signedness the row decides: `char`, `long` and `unsigned long`.
    #[must_use]
    pub const fn abi(self, abi: NativeAbi) -> HirType {
        match self {
            Self::Char => HirType::Int {
                bits: 8,
                signed: abi.char_signed,
            },
            Self::Long => HirType::Int {
                bits: abi.long_bits,
                signed: true,
            },
            Self::ULong => HirType::Int {
                bits: abi.long_bits,
                signed: false,
            },
            other => other.representation(),
        }
    }

    /// Whether this C type has values a TypeScript `number` cannot hold.
    ///
    /// A `double` represents every integer up to 2^53 exactly and nothing
    /// above it, so the 64-bit spellings need `bigint` and the narrower ones do
    /// not. On this target that is the whole LP64 family -- `long`, `size_t`
    /// and `ptrdiff_t` are 64 bits here, and giving `int64_t` exact values
    /// while its own underlying spelling rounded would be the worse of both.
    ///
    /// Target-dependent, and stated rather than assumed: LP64 is the model this
    /// compiler implements, and a target where `long` is 32 bits would move
    /// those three back.
    #[must_use]
    pub fn needs_exact_integer(self) -> bool {
        matches!(
            self,
            Self::Int64
                | Self::UInt64
                | Self::Long
                | Self::ULong
                | Self::Size
                | Self::Ptrdiff
                | Self::UIntPtr
        )
    }
}

/// The least and greatest value of an integer type; `None` for any other.
fn int_range(ty: &HirType) -> Option<(i128, i128)> {
    match ty {
        HirType::Int { bits, signed: true } => {
            let half = 1i128 << (bits - 1);
            Some((-half, half - 1))
        }
        HirType::Int {
            bits,
            signed: false,
        } => Some((0, (1i128 << bits) - 1)),
        _ => None,
    }
}

/// Whether a scalar brand's TypeScript side is a `bigint` (`BigInt64`) rather
/// than a `number` (`c_int`, `AsNumber<c_size_t>`, an enum member).
#[must_use]
pub fn over_bigint(snapshot: &SemanticSnapshot, ty: TypeId) -> bool {
    let Some(TypeKind::Intersection(parts)) = snapshot.types.get(ty.0 as usize).map(|t| &t.kind)
    else {
        return false;
    };
    parts.iter().any(|part| {
        matches!(
            snapshot.types.get(part.0 as usize).map(|t| &t.kind),
            Some(TypeKind::BigInt)
        )
    })
}

#[must_use]
pub fn scalar(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<Scalar> {
    if let Some(scalar) = enum_scalar(snapshot, ty) {
        return Some(scalar);
    }
    labelled(snapshot, ty).or_else(|| slot_of(snapshot, ty))
}

/// `number & { readonly __c_of?: T }`: a number that is one of `T`'s -- a
/// native memory slot's (`Slot<T>`), a copied record's field (`Copied<T>`,
/// `Fields<T>`). A plain number is assignable; the kind is `T`'s, which the
/// library's label decides like any other.
fn slot_of(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<Scalar> {
    let TypeKind::Intersection(parts) = &snapshot.types.get(ty.0 as usize)?.kind else {
        return None;
    };
    let [first, second] = parts.as_slice() else {
        return None;
    };
    let mut of = None;
    let mut over_number = false;
    for part in [first, second] {
        match &snapshot.types.get(part.0 as usize)?.kind {
            TypeKind::Number => over_number = true,
            TypeKind::Object { properties } => {
                let [property] = properties.as_slice() else {
                    return None;
                };
                if !property.name.is_name("__c_of") || !property.readonly || !property.optional {
                    return None;
                }
                of = Some(present_scalar(snapshot, property.ty)?);
            }
            _ => return None,
        }
    }
    over_number.then_some(of?)
}

/// The kind `@nts/scalars` labels a type with, if it carries one of its
/// labels and nts can hold it: not a kind over the wrong carrier, and not two
/// kinds at once.
///
/// A label is the library's own (S7): a property of its name declared in
/// `declare module "@nts/scalars"`. One of the same name written anywhere else
/// is an ordinary property, so a program cannot spell a kind it did not take
/// from the library -- and its own brand beside one (`type UserId = Int32 & {
/// readonly __user: true }`) keeps the kind.
fn labelled(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<Scalar> {
    let TypeKind::Intersection(parts) = &snapshot.types.get(ty.0 as usize)?.kind else {
        return None;
    };
    let (mut carrier, mut kind, mut as_number) = (None, None, false);
    for part in parts {
        match &snapshot.types.get(part.0 as usize)?.kind {
            TypeKind::Number => carrier = Some(Carrier::Number),
            TypeKind::BigInt => carrier = Some(Carrier::BigInt),
            TypeKind::Object { properties } => {
                let [property] = properties.as_slice() else {
                    continue;
                };
                if !property.readonly
                    || !property.optional
                    || !declared_in(snapshot, property, SCALARS_MODULE)
                {
                    continue;
                }
                let found = match property.name.public_name()? {
                    // `AsNumber<C>`: a C kind wider than a number holds exactly,
                    // carried as one.
                    "__AsNumber" => {
                        as_number = true;
                        present_scalar(snapshot, property.ty)
                    }
                    label => Scalar::from_label(label),
                };
                // Two kinds at once is not a kind nts can hold.
                if kind.is_some_and(|known| Some(known) != found) {
                    return None;
                }
                kind = found;
            }
            _ => return None,
        }
    }
    let kind = kind?;
    let wanted = if !as_number && kind.needs_exact_integer() {
        Carrier::BigInt
    } else {
        Carrier::Number
    };
    (carrier? == wanted).then_some(kind)
}

/// What a scalar is carried as in the program.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Carrier {
    Number,
    BigInt,
}

/// Whether `property` is declared inside `declare module "{module}"`: one of
/// the compiler's own modules, [`SCALARS_MODULE`] or [`TYPES_MODULE`], whose
/// labels are its vocabulary. The same property written anywhere else is a
/// property like any other.
fn declared_in(
    snapshot: &SemanticSnapshot,
    property: &nts_semantic_schema::PropertyRecord,
    module: &str,
) -> bool {
    let mut at = property.declaration;
    while let Some(id) = at {
        let Some(node) = snapshot.nodes.get(id.0 as usize) else {
            return false;
        };
        if node.kind == NodeKind::Syntax(nts_semantic_schema::syntax::MODULE_DECLARATION) {
            // The module's name is its string literal, after its modifiers:
            // the specifier, without its quotes.
            return node
                .children
                .iter()
                .filter_map(|child| snapshot.nodes.get(child.0 as usize))
                .any(|child| {
                    child.kind == NodeKind::Syntax(nts_semantic_schema::syntax::STRING_LITERAL)
                        && child.text.as_ref().and_then(|text| text.as_utf8()) == Some(module)
                });
        }
        at = node.parent;
    }
    false
}

/// `CEnum<E, B>`: an enum that C takes as the integer brand `B`.
///
/// `E & { readonly __c_enum?: B }`, which the checker distributes over `E`'s
/// members, so it arrives as `member & brand` per member -- a union of them,
/// or one for a single-member enum. Every member a number literal, every
/// brand the one object, and `B` (optional, so `B | undefined`) a C integer:
/// an enum's members are integers, and nothing else is read as one.
fn enum_scalar(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<Scalar> {
    match &snapshot.types.get(ty.0 as usize)?.kind {
        TypeKind::Union(parts) => enum_members_scalar(snapshot, parts),
        TypeKind::Intersection(_) => enum_members_scalar(snapshot, &[ty]),
        #[expect(
            clippy::match_same_arms,
            reason = "keep audited semantic type variants explicit"
        )]
        TypeKind::NonPrimitive | TypeKind::UniqueSymbol => None,
        _ => None,
    }
}

/// The kind of `ty` without its absences: an optional slot's (`n?: c_int`,
/// `align?: CEnum<GtkAlign, c_uint>`), which holds its absence beside the
/// kind. For the kind a slot was **written** as (`docs/records/notebooks/scalar-numbers.md`,
/// S3) -- not for a representation, which the absence changes, and which
/// [`scalar`] answers.
#[must_use]
pub fn present_scalar(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<Scalar> {
    if let Some(kind) = scalar(snapshot, ty) {
        return Some(kind);
    }
    let TypeKind::Union(parts) = &snapshot.types.get(ty.0 as usize)?.kind else {
        return None;
    };
    let present: Vec<TypeId> = parts
        .iter()
        .copied()
        .filter(|part| {
            !matches!(
                snapshot.types.get(part.0 as usize).map(|t| &t.kind),
                Some(TypeKind::Undefined | TypeKind::Null)
            )
        })
        .collect();
    match present.as_slice() {
        [one] => scalar(snapshot, *one),
        members => enum_members_scalar(snapshot, members),
    }
}

/// [`enum_scalar`] over the members themselves, for a union the checker
/// flattened further -- an optional `CEnum` parameter is its members and
/// `undefined`, in one union.
fn enum_members_scalar(snapshot: &SemanticSnapshot, members: &[TypeId]) -> Option<Scalar> {
    branded_members(
        snapshot,
        members,
        |literal| matches!(literal, LiteralValue::Number(_)),
        "__c_enum",
    )
}

/// `CBool<B>`: a boolean C holds in the integer brand `B` -- `GLib`'s
/// `gboolean`, an `int`. `boolean & { readonly __c_bool?: B }`, which the
/// checker distributes into `true & brand | false & brand`. A parameter so
/// typed is `B`, and TypeScript's boolean widens into it; a result is `B`
/// read back as `!= 0`, as C reads an `int` as a truth value.
#[must_use]
pub fn int_bool(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<Scalar> {
    match &snapshot.types.get(ty.0 as usize)?.kind {
        TypeKind::Union(parts) => int_bool_members(snapshot, parts),
        #[expect(
            clippy::match_same_arms,
            reason = "keep audited semantic type variants explicit"
        )]
        TypeKind::NonPrimitive | TypeKind::UniqueSymbol => None,
        _ => None,
    }
}

fn int_bool_members(snapshot: &SemanticSnapshot, members: &[TypeId]) -> Option<Scalar> {
    branded_members(
        snapshot,
        members,
        |literal| matches!(literal, LiteralValue::Boolean(_)),
        "__c_bool",
    )
}

/// A union whose every member is a literal `is_member` accepts intersected
/// with one optional brand, `brand`, naming a C integer: `CEnum` and `CBool`.
fn branded_members(
    snapshot: &SemanticSnapshot,
    members: &[TypeId],
    is_literal: fn(&LiteralValue) -> bool,
    brand_name: &str,
) -> Option<Scalar> {
    let kind = |id: TypeId| snapshot.types.get(id.0 as usize).map(|record| &record.kind);
    let is_member =
        |id: TypeId| matches!(kind(id), Some(TypeKind::Literal(literal)) if is_literal(literal));
    let mut brand = None;
    for &member in members {
        let TypeKind::Intersection(parts) = kind(member)? else {
            return None;
        };
        let [a, b] = parts.as_slice() else {
            return None;
        };
        let object = match (is_member(*a), is_member(*b)) {
            (true, false) => *b,
            (false, true) => *a,
            _ => return None,
        };
        if brand.is_some_and(|seen| seen != object) {
            return None;
        }
        brand = Some(object);
    }
    let TypeKind::Object { properties } = kind(brand?)? else {
        return None;
    };
    let [property] = properties.as_slice() else {
        return None;
    };
    // The checker's escaped name: a source name beginning `__` has one more `_`. And
    // `c:types`' own label, as a scalar kind is `@nts/scalars'`: the integer a
    // `CEnum` or a `CBool` crosses as is a kind the strict check holds a value
    // to, so a property a program wrote under the same name is not one.
    if !property.name.is_name(brand_name.as_ref())
        || !property.readonly
        || !property.optional
        || property.kind != MemberKind::Field
        || !declared_in(snapshot, property, TYPES_MODULE)
    {
        return None;
    }
    let given: Vec<TypeId> = match kind(property.ty)? {
        TypeKind::Union(parts) => parts
            .iter()
            .copied()
            .filter(|p| !matches!(kind(*p), Some(TypeKind::Undefined)))
            .collect(),
        #[expect(
            clippy::match_same_arms,
            reason = "keep audited semantic type variants explicit"
        )]
        TypeKind::NonPrimitive | TypeKind::UniqueSymbol => vec![property.ty],
        _ => vec![property.ty],
    };
    let [given] = given.as_slice() else {
        return None;
    };
    scalar(snapshot, *given).filter(|scalar| matches!(scalar.representation(), HirType::Int { .. }))
}

pub(crate) mod schema;
pub use schema::{PROGRAM_GTYPE, is_layout, pointer, storage};
pub(crate) use schema::{
    composable_base, extends_com, extends_objc, gobject_parent, gtype_function, implemented,
    is_com_class, is_objc_class, objc_meta, objc_name, registered_by_a_runtime, superclass,
};

/// What `@ntsComposable Microsoft.UI.Xaml.Application <factory IID> <slot>
/// [xaml]` says of the composable class a program's class extends: the
/// class, the factory composing one, its `CreateInstance` slot, and whether
/// the subclass answers `WinUI`'s metadata provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Composable {
    pub class: String,
    pub factory: String,
    pub slot: u32,
    pub xaml: bool,
    /// The slots of the interfaces the class overrides that it leaves to its
    /// base, as C# does: each calls the base's own implementation.
    pub forwarded: Vec<Forwarded>,
}

/// A slot of an interface the class overrides in part, answered by calling
/// the same slot of the base's implementation with the same arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Forwarded {
    pub iid: String,
    pub slot: u32,
    pub signature: std::sync::Arc<FnPointer>,
}

/// A COM override's signature as the method has it: the interface pointer it
/// was reached through, each argument, and the value it answers. The
/// emitters call it by COM's convention -- an HRESULT, the value written
/// through a pointer after the arguments -- so a `Void` result is a method
/// answering only its HRESULT. A number, a `boolean`, a record by value, an
/// object (a reference the caller owns, `nts_com_answer`) or a string (an
/// `HSTRING` of its own, `nts_com_answer_string`) is answered.
pub(crate) fn override_signature(
    snapshot: &SemanticSnapshot,
    signature: &nts_semantic_schema::SignatureRecord,
) -> Result<FnPointer, String> {
    // A string answered is the slot's `HSTRING`, made from the method's string
    // where the adapter writes it (`nts_com_answer_string`).
    if is_hstring(snapshot, signature.return_type) {
        let mut parameters = vec![Type::Pointer(Pointee::Void)];
        for parameter in &signature.parameters {
            let ty = slot_parameter(snapshot, parameter.ty).ok_or_else(|| {
                format!(
                    "parameter `{}`, whose type has no C type the runtime could pass",
                    parameter.name
                )
            })?;
            parameters.push(ty);
        }
        return Ok(FnPointer::spell(
            parameters,
            Type::Managed(ManagedType::String),
        ));
    }
    let Some(
        result @ (Type::Void | Type::Bool | Type::Scalar(_) | Type::Record(_) | Type::Pointer(_)),
    ) = abi_type(snapshot, signature.return_type)
    else {
        return Err("a result with no C type the slot could answer".to_owned());
    };
    let mut parameters = vec![Type::Pointer(Pointee::Void)];
    for parameter in &signature.parameters {
        let ty = slot_parameter(snapshot, parameter.ty).ok_or_else(|| {
            format!(
                "parameter `{}`, whose type has no C type the runtime could pass",
                parameter.name
            )
        })?;
        parameters.push(ty);
    }
    Ok(FnPointer::spell(parameters, result))
}

/// A Windows Runtime slot's parameter as C passes it: its ABI type, or for a
/// string, its `HSTRING` handle.
fn slot_parameter(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<Type> {
    if is_hstring(snapshot, ty) {
        return Some(Type::Pointer(Pointee::Void));
    }
    abi_type(snapshot, ty).filter(|ty| *ty != Type::Void)
}

/// Whether a binding's type is the Windows Runtime's string, `HString`.
pub(crate) fn is_hstring(snapshot: &SemanticSnapshot, ty: TypeId) -> bool {
    string_encoding(snapshot, ty) == Some(Encoding::HString)
}

/// The C signature a forwarded slot is called with, and calls its base's
/// with: the interface pointer, each argument, and a result's pointer last,
/// answering an HRESULT. Nothing is converted, so a result of any type is one
/// pointer, and a record by value crosses as the platform passes it; what is
/// refused is a result the binding spells as `out` parameters' fields.
pub(crate) fn forward_signature(
    snapshot: &SemanticSnapshot,
    signature: &nts_semantic_schema::SignatureRecord,
) -> Result<FnPointer, String> {
    let mut parameters = vec![Type::Pointer(Pointee::Void)];
    for parameter in &signature.parameters {
        // A string is an `HSTRING` handle at the slot, passed on untouched.
        let ty = slot_parameter(snapshot, parameter.ty)
            .ok_or_else(|| format!("parameter `{}`, whose type has no C type", parameter.name))?;
        parameters.push(ty);
    }
    if is_hstring(snapshot, signature.return_type) {
        parameters.push(Type::Pointer(Pointee::Void));
        return Ok(FnPointer::spell(parameters, Type::Scalar(Scalar::Int32)));
    }
    match abi_type(snapshot, signature.return_type) {
        Some(Type::Void) => {}
        Some(_) => parameters.push(Type::Pointer(Pointee::Void)),
        None => return Err("a result the binding spells as `out` parameters' fields".to_owned()),
    }
    Ok(FnPointer::spell(parameters, Type::Scalar(Scalar::Int32)))
}

/// The name a Windows Runtime member has in the idiomatic surface: its ABI
/// name in camelCase, as the Windows Runtime's JavaScript projection spelled
/// it -- `GetFolderFromPathAsync` is `getFolderFromPathAsync`, and a leading
/// acronym is lowered whole, `UIElement` as `uiElement` and `IOStream` as
/// `ioStream`. One derivation, which `bind-winmd` writes the names by and
/// lowering checks a slot's name against.
#[must_use]
pub fn js_name(abi: &str) -> String {
    let chars: Vec<char> = abi.chars().collect();
    let upper = chars.iter().take_while(|c| c.is_ascii_uppercase()).count();
    let lowered = match upper {
        0 => 0,
        // All capitals, `ID`, or one capital before the rest: every one.
        n if n == chars.len() || n == 1 => n,
        // An acronym and then a word, `UIElement`: all but the word's first.
        n if chars.get(n).is_some_and(char::is_ascii_lowercase) => n - 1,
        // An acronym and then a digit or an underscore, `X509`: all of it.
        n => n,
    };
    chars
        .iter()
        .enumerate()
        .map(|(at, c)| {
            if at < lowered {
                c.to_ascii_lowercase()
            } else {
                *c
            }
        })
        .collect()
}

#[cfg(test)]
mod js_name_tests {
    use super::js_name;

    #[test]
    fn a_name_is_camel_cased_as_the_javascript_projection_did() {
        for (abi, js) in [
            ("GetFolderFromPathAsync", "getFolderFromPathAsync"),
            ("Content", "content"),
            ("UIElement", "uiElement"),
            ("IOStream", "ioStream"),
            ("ID", "id"),
            ("X509Certificate", "x509Certificate"),
            ("Activate", "activate"),
            ("already", "already"),
        ] {
            assert_eq!(js_name(abi), js, "{abi}");
        }
    }
}

/// Whether a declared parameter is TypeScript's `object`, or `object | null`.
///
/// The schema's explicit nonprimitive category.
/// The same test `FuncBuilder::is_the_object_type` makes in lowering; kept here
/// rather than shared because the two crates' copies should become one, and
/// that is a change to lowering for another day.
pub(crate) fn is_object_pointer(snapshot: &SemanticSnapshot, ty: TypeId) -> bool {
    let kind = |id: TypeId| snapshot.types.get(id.0 as usize).map(|record| &record.kind);
    let object = |id: TypeId| matches!(kind(id), Some(TypeKind::NonPrimitive));
    match kind(ty) {
        Some(TypeKind::Union(parts)) => {
            let [a, b] = parts.as_slice() else {
                return false;
            };
            (object(*a) && matches!(kind(*b), Some(TypeKind::Null)))
                || (object(*b) && matches!(kind(*a), Some(TypeKind::Null)))
        }
        _ => object(ty),
    }
}

/// A `string` result is C's `const char *`, copied into a string at the call;
/// `string | null` makes NULL a `null`. The free function, if any, comes from
/// the declaration's `@ntsFree`, where the callee is resolved. A `StringView`
/// result is C's `const NtsStringView *`, copied exactly; `StringView | null`
/// makes NULL a `null`.
fn returned_string(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<ReturnedString> {
    let kind = snapshot.types.get(ty.0 as usize).map(|record| &record.kind);
    if string_encoding(snapshot, ty) == Some(Encoding::View) {
        return Some(ReturnedString {
            nullable: matches!(kind, Some(TypeKind::Union(_))),
            free: None,
            array: false,
            view: true,
        });
    }
    // A union of string literals -- lib.dom's spelling of a WebIDL enum,
    // `CanvasFillRule` -- is a string that is never `null` by its type: the same
    // `const char *` a parameter of that type already takes (`is_string_literal`
    // in `parameter_slots`), answered as a non-nullable string. It was refused
    // as "a type with no native ABI" on the return side only.
    if is_string_literal(snapshot, ty) {
        return Some(ReturnedString {
            nullable: false,
            free: None,
            array: false,
            view: false,
        });
    }
    is_string(snapshot, ty).then_some(ReturnedString {
        nullable: !matches!(kind, Some(TypeKind::String)),
        free: None,
        array: false,
        view: false,
    })
}
/// A returned `string[]`, or `string[] | null` -- whether it is nullable --
/// read from C's NULL-terminated `char **`.
///
/// Plain, where a parameter is `CStrings<Q>`: a result is the program's own
/// value, so markers on it would follow it into every variable it is stored
/// in. The spelling is decided the way a returned string's is instead.
fn returned_strings(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<bool> {
    let kind_of = |id: TypeId| snapshot.types.get(id.0 as usize).map(|record| &record.kind);
    let is_array = |id: TypeId| matches!(kind_of(id), Some(TypeKind::Array(element)) if matches!(kind_of(*element), Some(TypeKind::String)));
    if is_array(ty) {
        return Some(false);
    }
    let TypeKind::Union(parts) = kind_of(ty)? else {
        return None;
    };
    let [a, b] = parts.as_slice() else {
        return None;
    };
    let null = |id: TypeId| matches!(kind_of(id), Some(TypeKind::Null));
    ((null(*a) && is_array(*b)) || (null(*b) && is_array(*a))).then_some(true)
}

/// Whether `name` could be a C function's name: what `@ntsFree` may say.
#[must_use]
pub fn is_c_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
mod handles {
    use super::{Handle, Pointee, Spelling};

    fn class(chain: &[&str]) -> Pointee {
        let (tag, ancestors) = chain.split_last().expect("a chain has a tag");
        Pointee::Opaque(Handle {
            tag: (*tag).to_owned(),
            ancestors: ancestors.iter().map(|&a| a.to_owned()).collect(),
            family: super::Family::C,
            interface: false,
            spelling: Spelling::Tag,
        })
    }

    /// Upward along the declared chain, and nowhere else.
    ///
    /// The downward and sideways arms are the ones TypeScript cannot be
    /// trusted with alone: `widget as GtkButton` typechecks, because the two
    /// types overlap.
    #[test]
    fn a_handle_converts_upward_along_its_chain_and_nowhere_else() {
        let object = class(&["_GObject"]);
        let widget = class(&["_GObject", "_GtkWidget"]);
        let button = class(&["_GObject", "_GtkWidget", "_GtkButton"]);
        let label = class(&["_GObject", "_GtkWidget", "_GtkLabel"]);
        let plain = Pointee::Opaque("_GtkWidget".into());

        assert!(button.converts_to(&widget));
        assert!(button.converts_to(&object));
        assert!(widget.converts_to(&object));
        assert!(button.converts_to(&Pointee::Const(Box::new(widget.clone()))));
        assert!(button.converts_to(&Pointee::Void));

        assert!(!widget.converts_to(&button), "downcast");
        assert!(!label.converts_to(&button), "sibling");
        assert!(
            !button.converts_to(&button),
            "a conversion to itself is equality, not this"
        );
        // Same tag, no chain: a plain `Opaque` is a different declaration of
        // the struct, and nothing says it is the same class.
        assert!(!button.converts_to(&plain));
        assert!(!plain.converts_to(&widget));
        // A chain that shares the parent's tag but not its ancestry.
        assert!(!class(&["_Other", "_GtkWidget", "_GtkButton"]).converts_to(&widget));
    }
}

/// `5F6B544A-2F53-48E1-91A3-F78B50A6345C`, with or without braces.
/// An IID as the two words of its sixteen bytes, low then high, in the order
/// a GUID lies in memory (`Data1` to `Data3` little-endian, then `Data4` as
/// written): what the runtime's COM helpers take, so an IID crosses as two
/// integers the compiler already knows rather than text parsed on every call
/// -- measured on Windows at 440 ns of parse against 12.5 ns for the
/// `QueryInterface` it served. `None` for text that is not one.
pub fn iid_words(text: &str) -> Option<(u64, u64)> {
    if !is_interface_id(text) {
        return None;
    }
    let hex: String = text.chars().filter(char::is_ascii_hexdigit).collect();
    let byte = |at: usize| u8::from_str_radix(&hex[at * 2..at * 2 + 2], 16).ok();
    // The three leading fields are big-endian in the text and little-endian
    // in memory; `Data4` is bytes in both.
    let order = [3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15];
    let mut bytes = [0u8; 16];
    for (at, from) in order.into_iter().enumerate() {
        bytes[at] = byte(from)?;
    }
    let (low, high) = bytes.split_at(8);
    Some((
        u64::from_le_bytes(low.try_into().ok()?),
        u64::from_le_bytes(high.try_into().ok()?),
    ))
}

pub(crate) fn is_interface_id(text: &str) -> bool {
    let bare = text
        .strip_prefix('{')
        .and_then(|t| t.strip_suffix('}'))
        .unwrap_or(text);
    let groups: Vec<&str> = bare.split('-').collect();
    groups.len() == 5
        && groups.iter().zip([8, 4, 4, 4, 12]).all(|(group, length)| {
            group.len() == length && group.chars().all(|c| c.is_ascii_hexdigit())
        })
}

#[cfg(test)]
mod iid_tests {
    /// The words are the GUID's bytes as they lie in memory: `IUnknown` is
    /// all zero but `C0` first and `46` last in `Data4`, and `IInspectable`'s
    /// three leading fields reverse byte by byte while `Data4` does not.
    #[test]
    fn an_iid_crosses_as_its_memory_words() {
        assert_eq!(
            super::iid_words("00000000-0000-0000-C000-000000000046"),
            Some((0, 0x4600_0000_0000_00C0))
        );
        assert_eq!(
            super::iid_words("{AF86E2E0-B12D-4C6A-9C5A-D7AA65101E90}"),
            Some((0x4C6A_B12D_AF86_E2E0, 0x901E_1065_AAD7_5A9C))
        );
        assert_eq!(super::iid_words("AF86E2E0"), None);
    }
}

#[cfg(test)]
mod data_model {
    use super::{HirType, NativeAbi, Scalar, Targets};

    fn int(bits: u8, signed: bool) -> HirType {
        HirType::Int { bits, signed }
    }

    /// Each row's C, read off the row: `char`'s sign and `long`'s width are
    /// the only scalars that differ, and HIR holds both rows' values.
    #[test]
    fn each_row_says_what_its_c_makes_of_char_and_long() {
        assert_eq!(Scalar::Char.abi(NativeAbi::LP64), int(8, true));
        assert_eq!(
            Scalar::Char.abi(NativeAbi::LP64_UNSIGNED_CHAR),
            int(8, false)
        );
        assert_eq!(Scalar::Char.abi(NativeAbi::LLP64), int(8, true));
        assert_eq!(Scalar::Long.abi(NativeAbi::LP64), int(64, true));
        assert_eq!(Scalar::ULong.abi(NativeAbi::LLP64), int(32, false));
        assert_eq!(Scalar::Int.abi(NativeAbi::LLP64), int(32, true));
        assert_eq!(Scalar::Char.representation(), int(16, true));
        assert_eq!(
            NativeAbi::of("linux", "aarch64"),
            NativeAbi::LP64_UNSIGNED_CHAR
        );
        assert_eq!(
            NativeAbi::of("android", "aarch64"),
            NativeAbi::LP64_UNSIGNED_CHAR
        );
        assert_eq!(NativeAbi::of("macos", "aarch64"), NativeAbi::LP64);
        assert_eq!(NativeAbi::of("linux", "x86_64"), NativeAbi::LP64);
        assert_eq!(NativeAbi::of("windows", "aarch64"), NativeAbi::LLP64);
    }

    /// A store fits every target (the intersection); a read is what any
    /// target's C may hand in (the union); a root crosses at the narrowest
    /// type holding the first.
    #[test]
    fn a_store_fits_every_row_and_a_read_is_any_rows() {
        let x86 = Targets::only(NativeAbi::LP64);
        let arm = Targets::only(NativeAbi::LP64_UNSIGNED_CHAR);
        let both = Targets::of(&[NativeAbi::LP64, NativeAbi::LP64_UNSIGNED_CHAR]);
        assert_eq!(Scalar::Char.range_on(x86), Some((-128, 127)));
        assert_eq!(Scalar::Char.range_on(arm), Some((0, 255)));
        assert_eq!(Scalar::Char.range_on(both), Some((0, 127)));
        assert_eq!(Scalar::Char.reach_on(both), Some((-128, 255)));
        assert_eq!(Scalar::Char.reach_on(x86), Scalar::Char.range_on(x86));
        assert_eq!(Scalar::Char.width_on(both), int(8, false));
        let linux_and_windows = Targets::of(&[NativeAbi::LP64, NativeAbi::LLP64]);
        assert_eq!(
            Scalar::Long.range_on(linux_and_windows),
            Some((-(1 << 31), (1 << 31) - 1))
        );
        assert_eq!(Scalar::Long.width_on(linux_and_windows), int(32, true));
        assert_eq!(
            Scalar::Long.reach_on(linux_and_windows),
            Some((-(1 << 63), (1 << 63) - 1))
        );
        assert_eq!(Scalar::Double.range_on(both), None);
    }

    /// Every row unless something names the build's: a set that defaulted to
    /// empty would have no range at all, which reads as nothing to check.
    #[test]
    fn no_named_target_is_every_row() {
        assert_eq!(Targets::default(), Targets::ALL);
        assert_eq!(Targets::of(&[]), Targets::ALL);
        assert_eq!(Targets::ALL.rows().count(), NativeAbi::ALL.len());
        assert_eq!(Scalar::Char.range_on(Targets::ALL), Some((0, 127)));
    }
}

#[cfg(test)]
mod recursive_abi_tests {
    use super::*;
    use nts_semantic_schema::{ParameterRecord, SignatureId, SignatureRecord, TypeRecord};

    fn callback() -> SemanticSnapshot {
        SemanticSnapshot {
            types: vec![
                TypeRecord {
                    kind: TypeKind::Void,
                    symbol: None,
                },
                TypeRecord {
                    kind: TypeKind::Boolean,
                    symbol: None,
                },
                TypeRecord {
                    kind: TypeKind::Function(SignatureId(0)),
                    symbol: None,
                },
            ],
            signatures: vec![SignatureRecord {
                parameters: Vec::new(),
                return_type: TypeId(0),
                type_parameters: Vec::new(),
                is_construct: false,
                type_predicate: None,
                this_type: None,
            }],
            ..SemanticSnapshot::default()
        }
    }

    #[test]
    fn a_callback_returning_or_accepting_itself_has_no_c_abi() {
        let mut snapshot = callback();
        assert!(matches!(
            abi_type(&snapshot, TypeId(2)),
            Some(Type::FnPointer(_))
        ));
        snapshot.signatures[0].return_type = TypeId(2);
        assert!(abi_type(&snapshot, TypeId(2)).is_none());
        assert!(no_abi_type(&snapshot, TypeId(2), "foo", None).contains(
            "foreign function `foo`'s return, a type that refers to itself and has no C ABI"
        ));
        snapshot.signatures[0].return_type = TypeId(0);
        snapshot.signatures[0].parameters.push(ParameterRecord {
            name: "callback".to_owned(),
            ty: TypeId(2),
            optional: false,
            rest: false,
        });
        assert!(abi_type(&snapshot, TypeId(2)).is_none());
        assert!(
            no_abi_type(&snapshot, TypeId(2), "foo", Some("callback"))
                .contains("parameter `callback`, a type that refers to itself and has no C ABI")
        );
    }

    #[test]
    fn two_parameters_of_one_type_are_siblings_not_a_cycle() {
        let mut snapshot = callback();
        snapshot.signatures[0].parameters = ["left", "right"]
            .map(|name| ParameterRecord {
                name: name.to_owned(),
                ty: TypeId(1),
                optional: false,
                rest: false,
            })
            .into();
        assert!(matches!(
            abi_type(&snapshot, TypeId(2)),
            Some(Type::FnPointer(_))
        ));
    }

    #[test]
    fn recursive_intersection_properties_and_bound_pointers_stop() {
        let mut snapshot = callback();
        snapshot.types[0].kind = TypeKind::Intersection(vec![TypeId(0)]);
        assert!(schema::property(&snapshot, TypeId(0), "__c_opaque").is_none());
        snapshot.types[0].kind = TypeKind::Object {
            properties: Vec::new(),
        };
        snapshot.bound_types.insert(TypeId(0), TypeId(1));
        snapshot.bound_types.insert(TypeId(1), TypeId(0));
        assert!(schema::pointer(&snapshot, TypeId(0)).is_none());
    }
}
