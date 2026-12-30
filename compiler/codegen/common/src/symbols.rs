//! What a name becomes in an object file.
//!
//! # Why this is shared
//!
//! An exported symbol is an ABI a human links against, so it cannot depend on
//! which backend produced the object. The mangling was the C backend's, which
//! was right while there was one backend and wrong the moment there were two:
//! `module#init` became `module__init` in the C output and `@"module#init"` in
//! the LLVM output, and a driver could link against exactly one of them.
//!
//! So the rule lives here and both backends read it. It is still *C's* rule --
//! reserved words, header collisions, punctuation no C identifier may carry --
//! and that is fine: the linkage name has to be a name every toolchain on the
//! way to an executable can carry, and C's is the narrowest of them.

/// Identifiers C will not let us use for a function.
///
/// C11 keywords, the macros `<stdbool.h>` defines, `main`, and the standard
/// library names declared by the headers the runtime needs. TypeScript has no
/// such restriction, so `function double()` and `function div()` are both
/// perfectly good source that cannot be spelled that way in C.
///
/// # The real fix, not done here
///
/// This list is bounded only by which headers the generated file includes, and
/// that is the wrong thing to depend on: adding one header could rename a user's
/// exported function. The runtime belongs in its own translation unit, with a
/// header declaring only the types and prototypes -- then the generated file
/// includes no system headers at all and the collision surface is the runtime's
/// own `nts_` prefix. That is a separate slice; this list makes the current
/// arrangement correct in the meantime.
const RESERVED: &[&str] = &[
    "_Alignas",
    "_Alignof",
    "_Atomic",
    "_Bool",
    "_Complex",
    "_Generic",
    "_Imaginary",
    "_Noreturn",
    "_Static_assert",
    "_Thread_local",
    // C11 keywords and the macros `<stdbool.h>` defines. Header-declared names
    // are handled separately, by `collides_with_a_header`.
    "alignas",
    "alignof",
    "auto",
    "bool",
    "break",
    "case",
    "char",
    "const",
    "constexpr",
    "continue",
    "default",
    "do",
    "double",
    "else",
    "enum",
    "extern",
    "false",
    "float",
    "for",
    "goto",
    "if",
    "inline",
    "int",
    "long",
    "main",
    "nullptr",
    "register",
    "restrict",
    "return",
    "short",
    "signed",
    "sizeof",
    "static",
    "static_assert",
    "struct",
    "switch",
    "thread_local",
    "true",
    "typedef",
    "typeof",
    "union",
    "unsigned",
    "void",
    "volatile",
    "while",
];

/// Foreign symbols already have their linker spelling. Standard library names
/// are deliberately valid here: renaming `fabs` to protect a TS definition is
/// correct, but renaming a call to libc would call a different symbol.
#[must_use]
pub fn is_native_c_identifier(name: &str) -> bool {
    name.as_bytes()
        .first()
        .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        && !RESERVED.contains(&name)
}

/// The C spelling of a native record's member: its name, or its name with a
/// trailing `_` where that is a C reserved word -- lib.dom's
/// `ScrollIntoViewOptions.inline` is `inline_` -- which is the rule
/// [`c_identifier`] applies to a linkage name, and the one a header generator
/// binding the record follows too. The program writes `inline`; C reads
/// `inline_`.
#[must_use]
pub fn native_member(name: &str) -> String {
    if RESERVED.contains(&name) {
        format!("{name}_")
    } else {
        name.to_owned()
    }
}

/// Names the headers a generated file includes already use.
///
/// A generated file includes `nts_runtime.h` and nothing else, and that header
/// includes `<math.h>`, `<stdbool.h>`, `<stddef.h>` and `<stdint.h>`. Between
/// them that is the entire collision surface -- it no longer picks up the
/// hundreds of names `<stdio.h>` and `<stdlib.h>` declare, which is why the
/// runtime moved to its own translation unit.
///
/// A predicate rather than a list, because `<math.h>` declares every function in
/// three widths: `pow`, `powf`, `powl`. Listing all of them by hand is how
/// `nan` came to be missing, which a TypeScript function called `nan` then
/// found. Stripping the width suffix and asking about the stem covers all three
/// and cannot go stale.
///
/// A false positive costs an underscore on a name that did not need one. That is
/// the right direction to be wrong in: the alternative is a generated file that
/// does not compile, and the mangling is reversible by inspection either way.
/// Every `<math.h>` function and classification macro, in its `double`
/// spelling.
const MATH: &[&str] = &[
    "acos",
    "acosh",
    "asin",
    "asinh",
    "atan",
    "atan2",
    "atanh",
    "cbrt",
    "ceil",
    "copysign",
    "cos",
    "cosh",
    "erf",
    "erfc",
    "exp",
    "exp2",
    "expm1",
    "fabs",
    "fdim",
    "floor",
    "fma",
    "fmax",
    "fmin",
    "fmod",
    "fpclassify",
    "frexp",
    "hypot",
    "ilogb",
    "isfinite",
    "isgreater",
    "isgreaterequal",
    "isinf",
    "isless",
    "islessequal",
    "islessgreater",
    "isnan",
    "isnormal",
    "isunordered",
    "ldexp",
    "lgamma",
    "llrint",
    "llround",
    "log",
    "log10",
    "log1p",
    "log2",
    "logb",
    "lrint",
    "lround",
    "modf",
    "nan",
    "nearbyint",
    "nextafter",
    "nexttoward",
    "pow",
    "remainder",
    "remquo",
    "rint",
    "round",
    "scalbln",
    "scalbn",
    "signbit",
    "sin",
    "sinh",
    "sqrt",
    "tan",
    "tanh",
    "tgamma",
    "trunc",
];
/// Type names from `<stdint.h>` and `<stddef.h>`. Not functions, but a
/// function called `size_t` is still a redeclaration.
const TYPES: &[&str] = &[
    "int8_t",
    "int16_t",
    "int32_t",
    "int64_t",
    "uint8_t",
    "uint16_t",
    "uint32_t",
    "uint64_t",
    "intptr_t",
    "uintptr_t",
    "intmax_t",
    "uintmax_t",
    "size_t",
    "ptrdiff_t",
    "wchar_t",
    "offsetof",
    "NULL",
];

/// `<string.h>`, which the runtime includes for `memcpy`.
///
/// `basename` is here and `dirname` is not, and the difference is the point:
/// glibc declares `basename` in `<string.h>` under `_GNU_SOURCE`, so it
/// collides with a header this file actually includes. `dirname` lives in
/// `<libgen.h>`, which it does not -- and renaming a user's exported
/// function on account of a header nobody included is the failure mode the
/// note above describes. Both were hit on the first real module, which is
/// the evidence that the *general* answer is §27.1's namespaced ABI rather
/// than a longer list.
const STRING: &[&str] = &[
    "memchr",
    "memcmp",
    "memcpy",
    "memmove",
    "memset",
    "strcat",
    "strchr",
    "strcmp",
    "strcoll",
    "strcpy",
    "strcspn",
    "strerror",
    "strlen",
    "strncat",
    "strncmp",
    "strncpy",
    "strpbrk",
    "strrchr",
    "strspn",
    "strstr",
    "strtok",
    "strxfrm",
    "strdup",
    "strndup",
    "strnlen",
    "strcasecmp",
    "strncasecmp",
    "basename",
    "index",
    "rindex",
];

/// What `<unistd.h>`, `<fcntl.h>`, `<sys/stat.h>` and `<sys/socket.h>` declare.
///
/// The list that was missing, and its absence was a **silent wrong answer**
/// rather than a build error. `runtime/node/fs` exports `access`, and the
/// generated addon called `access(a0, a1)`, which is POSIX `access(2)`: a
/// module header pulled `<unistd.h>` in, the call
/// bound to libc's declaration, and an `NtsString *` went where a `const char *`
/// was expected. The Node lane measured it with the control that settles it --
/// the same binding exported as `probeAccess` answers `-2`, `0`, `-2` and
/// agrees with node, and as `access` answers `0` for every input. The binding
/// was right; the emitted C was calling a different function.
///
/// Nothing caught it and nothing could: no refusal, no clang error, the addon
/// links and loads and returns plausible numbers. It is the worst shape a
/// defect takes here, and it was waiting in the modules with the most native
/// surface -- `fs` has 133 bindings behind these names, and `net` and `dgram`
/// have `connect`, `listen`, `bind`, `send` and `socket`.
///
/// Names rather than headers, because the rule is about what a *linker* can
/// confuse. A TypeScript program is entitled to export `open`, and appending an
/// underscore is what it has always cost to say so -- the same rule `div` and
/// `strlen` already live under, reversible by inspection.
/// Object-like macros and type names from the headers the emitted C actually
/// includes.
///
/// **The macros are the dangerous half, and they are dangerous differently.**
/// A colliding *function* name is a redefinition the compiler points at; a
/// colliding macro substitutes before any declaration is seen, so the error
/// lands on a token nobody wrote:
///
/// ```text
/// NtsString * EOF = 0;          ->  NtsString * (-1) = 0;
/// result->EOF                   ->  result->(-1)
/// offsetof(NtsObj_Codes, EOF)   ->  offsetof(NtsObj_Codes, (-1))
/// ```
///
/// `node:dns` publishes `EOF` and `FILE` as *documented public API*, beside
/// `NODATA` and twenty more, so this is not a hypothetical name nobody would
/// write. And it reaches **every** namespace: a module-scope global, a struct
/// member, and the `offsetof` in a descriptor's reference map all take the name
/// from the same JavaScript identifier.
///
/// Bounded by what is included rather than by all of C: `program.c` includes
/// `nts_runtime.h`, and `addon.c` adds `node_api.h` and with it `<stdio.h>`,
/// `<stdlib.h>`, `<string.h>`, `<stdint.h>`, `<stddef.h>` and `<errno.h>`. That
/// is why `program.c` compiles in both spellings and only the wrapper fails --
/// a fix verified against `program.c` alone looks like it worked.
const HEADER_MACROS: &[&str] = &[
    // <stdio.h>
    "EOF",
    "FILE",
    "BUFSIZ",
    "FILENAME_MAX",
    "FOPEN_MAX",
    "L_tmpnam",
    "TMP_MAX",
    "SEEK_CUR",
    "SEEK_END",
    "SEEK_SET",
    "stdin",
    "stdout",
    "stderr",
    // <stddef.h>, <stdlib.h>
    "NULL",
    "offsetof",
    "EXIT_FAILURE",
    "EXIT_SUCCESS",
    "RAND_MAX",
    "MB_CUR_MAX",
    // <errno.h>. The `E*` family is long; these are the ones a JavaScript
    // program is likely to publish, and node's own `os.constants.errno` names
    // every one of them.
    "errno",
    "EACCES",
    "EADDRINUSE",
    "EAGAIN",
    "EBADF",
    "EBUSY",
    "ECONNREFUSED",
    "ECONNRESET",
    "EEXIST",
    "EINTR",
    "EINVAL",
    "EIO",
    "EISDIR",
    "EMFILE",
    "ENOENT",
    "ENOMEM",
    "ENOSPC",
    "ENOTDIR",
    "ENOTEMPTY",
    "EPERM",
    "EPIPE",
    "ERANGE",
    "EROFS",
    "ETIMEDOUT",
    "EWOULDBLOCK",
    // <assert.h>
    "assert",
    "static_assert",
];

const POSIX: &[&str] = &[
    // <unistd.h>
    "access",
    "alarm",
    "chdir",
    "chown",
    "close",
    "dup",
    "dup2",
    "execl",
    "execv",
    "execve",
    "_exit",
    "fchdir",
    "fchown",
    "fork",
    "fsync",
    "ftruncate",
    "getcwd",
    "getegid",
    "geteuid",
    "getgid",
    "getgroups",
    "gethostname",
    "getlogin",
    "getpgid",
    "getpgrp",
    "getpid",
    "getppid",
    "getuid",
    "isatty",
    "lchown",
    "link",
    "lseek",
    "pause",
    "pipe",
    "pread",
    "pwrite",
    "read",
    "readlink",
    "rmdir",
    "setgid",
    "setpgid",
    "setsid",
    "setuid",
    "sleep",
    "symlink",
    "sync",
    "truncate",
    "ttyname",
    "unlink",
    "usleep",
    "write",
    // <fcntl.h> and <sys/stat.h>
    "creat",
    "fchmod",
    "fcntl",
    "fstat",
    "lstat",
    "mkdir",
    "mkfifo",
    "mknod",
    "open",
    "openat",
    "stat",
    "umask",
    // <sys/socket.h> and <netdb.h>
    "accept",
    "bind",
    "connect",
    "getpeername",
    "getsockname",
    "getsockopt",
    "listen",
    "recv",
    "recvfrom",
    "send",
    "sendto",
    "setsockopt",
    "shutdown",
    "socket",
    "socketpair",
    // <stdlib.h> and <stdio.h>, the ones a program plausibly exports
    "abort",
    "atexit",
    "exit",
    "getenv",
    "putenv",
    "setenv",
    "unsetenv",
    "system",
    "rename",
    "remove",
    "printf",
    "fprintf",
    "sprintf",
    "snprintf",
    "puts",
    "fopen",
    "fclose",
    "fread",
    "fwrite",
    "fseek",
    "ftell",
    "rewind",
    "clearerr",
    "random",
    "srandom",
    "time",
    "clock",
];

fn collides_with_a_header(name: &str) -> bool {
    if MATH.contains(&name)
        || TYPES.contains(&name)
        || STRING.contains(&name)
        || POSIX.contains(&name)
        || HEADER_MACROS.contains(&name)
    {
        return true;
    }
    // `powf` and `powl` are the same declaration in another width.
    let stem = name
        .strip_suffix('f')
        .or_else(|| name.strip_suffix('l'))
        .unwrap_or(name);
    MATH.contains(&stem)
}

/// The first character of `name` that no C identifier may carry.
///
/// `c_identifier`'s first branch is injective and deliberately so: `#`, `.` and
/// `@` each get their own spelling "so that two different qualified names cannot
/// become one C name". But that branch only runs when the name contains one of
/// the five *qualifiers*, and a TypeScript property name may legally carry any
/// character at all:
///
/// ```text
/// class Holder { "a b": number = 1 }
/// ->  int32_t a b;
/// program.c:8:14: error: expected ';' at end of declaration list
/// ```
///
/// So the `else` returned it verbatim, and `_Static_assert(offsetof(NtsObj_Holder,
/// a b) == 24u, ...)` came with it. Found by the JVM lane, who had the same
/// defect in `jvm_member_name` and fixed it the same way after a hand-listed
/// `match` of six characters turned out to be short by twenty-two.
///
/// Reported rather than escaped. The catch-all in that first branch maps every
/// other character to `_`, which is **not** injective -- `a b` and `a+b` are one
/// C name -- and an injective escape costs every generated name its readability
/// for a construct no program in this tree writes. Naming the character says
/// where the fix goes if one ever does.
///
/// Non-ASCII passes: `is_alphanumeric` is Unicode-aware, a TypeScript identifier
/// may legitimately use it, and C11 admits it through universal character names.
/// That is a decision rather than an oversight, and it is the one to revisit
/// first if this ever reports something surprising.
#[must_use]
pub fn unspellable_in_c(name: &str) -> Option<String> {
    // A leading digit, which is the half the first version missed. `100` is
    // every-character-legal and is not an identifier, and `struct { NtsString *
    // 100; }` is the same `expected member name` clang reports for `a b`.
    //
    // Found by `http`, whose status table is `{ 100: "Continue", 101: ... }` --
    // and found only once an unrelated change let the code reaching that table
    // compile. The predicate had been "wrong but unreachable" for as long as it
    // had existed, which is the state a `_ => None` in the same family was in
    // this morning.
    if name.starts_with(|c: char| c.is_ascii_digit()) {
        return Some(format!("begins with `{}`", &name[..1]));
    }
    name.chars()
        .find(|c| !c.is_alphanumeric() && *c != '_' && !matches!(c, '#' | '.' | '<' | '>' | '@'))
        .map(|c| format!("contains `{c}`"))
}

/// The C spelling of a function name.
///
/// Appending an underscore is the whole rule: it is reversible by inspection,
/// which matters because an exported name is an ABI that a human will link
/// against. Names this backend generates itself (`v0`, `t0`, `b0`) are mangled
/// the same way, so a function called `v0` cannot shadow a parameter.
#[must_use]
/// One character of a qualified name, as C may spell it.
///
/// **The replacement this does was not injective**, and the collision was
/// reachable from ordinary source. Every character outside an identifier used
/// to become a single `_`, so `C` declaring `#$` and `#_` produced `C___`
/// twice and the program was refused with ``$` and `_` both need the C name
/// `C___``. 14 files of the slice-1 `test/language` population are that, all
/// of them the generated tests for identifiers spelled with `$`, `℘`, a
/// zero-width joiner and the like.
///
/// `_uXXXX_` is reversible by construction, so two different characters cannot
/// arrive at one spelling. The test is **ASCII** alphanumeric rather than
/// `char::is_alphanumeric`, which is Unicode-aware and would let `℘` through
/// into a C identifier that no compiler accepts -- the previous version asked
/// the Unicode question and then replaced the character anyway, so the two
/// halves disagreed about what an identifier is.
///
/// A raw `_` still passes through, which keeps every ordinary name unchanged:
/// this function is on the path of every emitted method, and churning
/// `Class__method` into something else would be a diff across the whole
/// backend for no one's benefit. The cost is that a source name containing the
/// literal text `_u0024_` could still collide with an escaped `$` -- which
/// `emit.rs` detects and refuses by name, as it did before, so the backstop is
/// unchanged and only the need for it is rarer.
fn escaped(c: char) -> String {
    if c.is_ascii_alphanumeric() || c == '_' {
        return c.to_string();
    }
    format!("_u{:04x}_", c as u32)
}

/// A name in `[A-Za-z0-9_]` alone, each other character escaped as
/// `c_identifier` escapes punctuation: for a symbol only one backend reads,
/// such as a descriptor's, which no linker or person sees. Replacing each
/// such character with `_` made `Форма` and `Точка` one LLVM symbol.
#[must_use]
pub fn ascii_identifier(name: &str) -> String {
    name.chars().map(escaped).collect()
}

/// The C symbol of the bridge from a foreign function pointer to `target`,
/// the compiled function C calls through it. One spelling for every backend,
/// since the name is what a native operation and its definition agree on.
#[must_use]
pub fn bridge_name(
    target: &str,
    signature: &nts_core::hir::native::FnPointer,
    once: bool,
    bridging: &nts_core::hir::Bridging,
) -> String {
    let kind = if once { "Once" } else { "" };
    // A bridge that converts a parameter -- boxes a record, makes an array --
    // is another bridge than one that does not, for the same closure and
    // signature.
    let mut name = format!(
        "__nts_bridge{kind}_{}_{}",
        c_identifier(target),
        signature.name
    );
    for parameter in &bridging.boxed {
        name.push_str("_B");
        name.push_str(&parameter.at.to_string());
    }
    for array in &bridging.arrays {
        name.push_str("_H");
        name.push_str(&array.at.to_string());
    }
    name
}

#[cfg(test)]
thread_local! {
    static IDENTIFIER_RENDERINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn reset_identifier_renderings() {
    IDENTIFIER_RENDERINGS.set(0);
}
#[cfg(test)]
pub(crate) fn identifier_renderings() -> usize {
    IDENTIFIER_RENDERINGS.get()
}

#[must_use]
pub fn c_identifier(name: &str) -> String {
    #[cfg(test)]
    IDENTIFIER_RENDERINGS.update(|count| count + 1);
    let spelled = c_identifier_spelling(name);
    assert!(
        spelled
            .chars()
            .next()
            .is_some_and(|c| c == '_' || c == '$' || c.is_alphabetic())
            && spelled
                .chars()
                .all(|c| c == '_' || c == '$' || c.is_alphanumeric()),
        "invalid emitted C identifier {spelled:?} from {name:?}"
    );
    spelled
}

/// A private source spelling used inside an identity-indexed generated name.
///
/// Ordinary source spellings retain their readable C form; a spelling inside
/// nts's reserved namespace is escaped as its complete UTF-8 bytes followed by
/// its readable C spelling. The escape image starts `__nts_source_`, so every
/// source name that could impersonate an
/// escaped name is itself escaped, injectively. Functions and globals combine
/// this component with their producer role and stable ordinal. Their complete
/// private image is disjoint from other generated roles, C keywords and all
/// conforming header identifiers/macros. Diagnostics always retain the HIR name.
///
/// Published ABI names never use this function: they are literal contracts and
/// public `__nts_` spellings are refused, whether a generated name collides now
/// or not. The ordinary C keyword suffix policy remains [`c_identifier`]'s.
#[must_use]
pub fn c_private_source(name: &str) -> String {
    c_private_source_spelled(name, c_identifier(name))
}

pub(crate) fn c_private_source_spelled(name: &str, spelled: String) -> String {
    if !name.starts_with("__nts_") {
        return spelled;
    }
    let mut out = String::from("__nts_source_");
    for byte in name.as_bytes() {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out.push_str("__");
    out.push_str(&spelled);
    out
}

fn c_identifier_spelling(name: &str) -> String {
    // `{ "": n }` declares a property whose name is empty. `_` alone is its
    // spelling and no other name's: one that begins with `_` ends with another
    // (`_` is `__`), and every escape is longer.
    if name.is_empty() {
        return "_".to_owned();
    }
    // A qualified name carries punctuation no C identifier may: `Class#method`
    // for a method, `Class.method` for a static one, `Class<id>` for one
    // instantiation of a generic class, and `name@module` for a function whose
    // plain name another module also declares. None can appear in a TypeScript
    // identifier, which is why they were chosen, and each gets its *own*
    // spelling here so that two different qualified names cannot become one C
    // name -- one class may declare `static foo()` and `foo()` together.
    //
    // `<` and `>` map the way `object_type_name` maps them, because the struct
    // and its methods have to agree.
    if name.contains(['#', '.', '<', '>', '@']) {
        return name
            .replace('#', "__")
            .replace('.', "___")
            .replace('@', "____")
            .chars()
            .map(escaped)
            .collect();
    }
    let generated = matches!(name.as_bytes().first(), Some(b'v' | b't' | b'b'))
        && name.len() > 1
        && name[1..].bytes().all(|b| b.is_ascii_digit());

    let spelled = if matches!(name, "malloc" | "free" | "nts_native_malloc")
        || RESERVED.contains(&name)
        || collides_with_a_header(name)
        || generated
        || name.starts_with('_')
    {
        format!("{name}_")
    } else {
        name.to_string()
    };
    // JavaScript identifier parts include joiners and combining marks that
    // the C identifier contract cannot spell literally. Qualified members
    // already pass through `escaped`; unqualified source names need the same
    // spelling for these parts. ASCII display-label punctuation is still an
    // error, and the emitted-name collision checks remain authoritative.
    if spelled
        .chars()
        .any(|c| !c.is_ascii() && !c.is_alphanumeric())
    {
        spelled
            .chars()
            .map(|c| {
                if !c.is_ascii() && !c.is_alphanumeric() {
                    escaped(c)
                } else {
                    c.to_string()
                }
            })
            .collect()
    } else {
        spelled
    }
}

/// The C spelling of a *struct member*, which is a narrower namespace than a
/// linkage name and has one collision of its own.
///
/// Every managed object begins with `NtsHeader header;` -- that is what lets a
/// provider read the descriptor without knowing the type -- so a TypeScript
/// field called `header` is a second member of that name in the same struct.
/// clang says `duplicate member`, and then every `_Static_assert` about the
/// layout fails as well, because `offsetof` no longer names one thing. Ten of
/// `assert`'s errors were that one field, and `assert/src/error.ts` is entitled
/// to it: node's `AssertionError` does not expose the name, so nothing outside
/// can see what it is called.
///
/// The same underscore rule as [`c_identifier`], for the same reason: it is
/// reversible by inspection. It is a separate function rather than an addition
/// to the reserved list because the collision is a member's, not a linker's --
/// a *function* named `header` is fine, and there is no reason to rename it.
#[must_use]
pub fn c_member(name: &str) -> String {
    let spelled = c_identifier(name);
    if spelled == "header" {
        format!("{spelled}_")
    } else {
        spelled
    }
}

/// The C spelling of a module-scope *global*, given the function names the
/// program also emits.
///
/// A third namespace, and the third time this has come up. [`c_identifier`]
/// answers the linker's question and [`c_member`] answers a struct's; this one
/// answers C's file scope, where a program's own functions and its own globals
/// share one space that TypeScript keeps apart. `process` declares a function
/// `version()` and a module-scope `const version`, which C reads as
/// `redefinition of 'version' as different kind of symbol`.
///
/// The *function* keeps the plain name rather than the global, because a
/// function name can be an exported linkage symbol that something outside links
/// against, and a global is reached through the wrapper this compiler generates.
/// Renaming the half that has no external contract is the cheaper half.
///
/// # Not a namespace, and that was tried
///
/// Prefixing every global with `nts_g_` closes this *and* the header-macro
/// collision that `node:dns` hit -- but only for globals, and the same
/// `EOF` reaches a **struct member** and the `offsetof` in a descriptor's
/// reference map by the same route. A guarantee that covers one of the three
/// namespaces is the weaker half of two mechanisms for one hazard, so the
/// header names live in [`HEADER_MACROS`] where `c_identifier` applies them to
/// all three, and this stays the small rule it was.
#[must_use]
pub fn c_global<'a>(name: &str, mut functions: impl Iterator<Item = &'a str>) -> String {
    c_global_spelled(c_identifier(name), |spelled| {
        functions.any(|function| c_identifier(function) == spelled)
    })
}

pub(crate) fn c_global_indexed(name: &str, functions: &rustc_hash::FxHashSet<String>) -> String {
    c_global_spelled(c_identifier(name), |spelled| functions.contains(spelled))
}

/// The one public-global suffix policy, shared by the legacy adapter and the
/// frozen source plan. The caller supplies a lookup, never another spelling rule.
fn c_global_spelled(spelled: String, occupied: impl FnOnce(&str) -> bool) -> String {
    if occupied(&spelled) {
        format!("{spelled}_")
    } else {
        spelled
    }
}

/// What a name becomes on the JVM.
///
/// # A second rule, deliberately beside the first
///
/// [`c_identifier`] exists because a native linkage name has to survive every
/// toolchain on the way to an executable, and C's is the narrowest of them. The
/// JVM's constraint is a different one and much looser: JVMS 4.2.2 forbids
/// exactly `.`, `;`, `[` and `/` in a member name, plus `<` and `>` outside the
/// two names the format reserves. There are no reserved words, because a class
/// file is not Java source -- `int`, `class` and `new` are all perfectly good
/// method names, and a TypeScript program that uses one needs no rescuing.
///
/// The two rules live in one file so the difference between them is visible in
/// a diff. Applying C's rule here would rename functions for a constraint the
/// JVM does not have, and the two artifacts would disagree about what a program
/// exports.
///
/// # And there is a third constraint, which is the one that binds
///
/// **`d8` is stricter than the JVM.** DEX's `SimpleName` grammar does not admit
/// `@`, and a class file the JVM loads without complaint is then refused:
///
/// ```text
/// Field name '__@kCount@2' cannot be represented in dex format.
/// ```
///
/// That is `benchmarks/cases/symbol-keys`, whose symbol-keyed property becomes a
/// field with the symbol's identity in its name. It verified, it ran, it agreed
/// with node -- and it could not reach Android, which is the one thing this
/// backend targets that the others do not. Found by dexing all sixty cases;
/// **it is the only one of the sixty** -- which is a fact about the sixty and
/// not about the rule. Asserting the rule instead (`dex_can_spell` over every
/// mangled ASCII name) found twenty-two more the same minute, including the
/// space in `class C { "a b": number }`.
///
/// So the rule is the JVM's *and* DEX's, and the paragraph above is now the
/// reason the two are different rather than the reason to prefer the looser
/// one. Anything DEX forbids that this compiler can emit belongs here.
///
/// # Two names can share one spelling
///
/// Every ASCII mark becomes `$`, `#` included, so a name the compiler makes
/// with `#` -- which no TypeScript name can hold -- is still spelled like a
/// name the program declares with `$`: `module#init` and `module$init` are
/// both `module$init`. **A synthesized name picks against the spellings already
/// taken, not against the names**: the JVM backend's method-limit helpers
/// (`F#split<k>`, in `nts_codegen_jvm::split`) skip any `k` whose spelling a
/// declared function has, and the next synthesized name should do the same.
///
/// # Distinct Unicode identifier parts
///
/// Replacing both U+200C and U+200D with `$` made the two exports `$\u200C`
/// and `$\u200D` declare one `$$(D)D`, so the whole program class was declined.
/// Escape those two parts distinctly. U+00A2 is a currency symbol: legal in
/// Java source identifiers as well as JVMS and pre-040 DEX names. Java source
/// matters too: the benchmark driver interpolates this result into a call.
///
/// A non-ASCII marker keeps every existing ASCII spelling stable. Doubling a
/// literal marker keeps a written escape lookalike distinct from an escaped
/// joiner; other Unicode letters retain their names. This does not change the
/// older ASCII punctuation collisions above, whose guards remain necessary.
///
/// Passing the joiners through Java source cannot rescue them: javac ignores
/// identifier-ignorable characters, so those source names would collapse again.
/// The ASCII-only sweep missed this DEX gap (U+2000..U+200F); the existing
/// zero-width/Japanese control below records why these two need escaping.
#[must_use]
pub fn jvm_member_name(raw: &str) -> String {
    let mut spelled = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\u{00a2}' => spelled.push_str("\u{00a2}\u{00a2}"),
            '\u{200c}' => spelled.push_str("\u{00a2}u200c$"),
            '\u{200d}' => spelled.push_str("\u{00a2}u200d$"),
            // Preserve the existing ASCII ABI, including module#init ->
            // module$init. Only the Unicode escape namespace changes here.
            other if other.is_ascii() && !other.is_ascii_alphanumeric() && other != '_' => {
                spelled.push('$');
            }
            other => spelled.push(other),
        }
    }
    assert!(
        dex_can_spell(&spelled),
        "invalid emitted JVM member name {spelled:?} from {raw:?}"
    );
    spelled
}

/// Whether a member name survives `d8`, in the ASCII range this compiler emits.
///
/// Not a general DEX validator: `SimpleName` admits large unicode ranges and a
/// TypeScript identifier may legitimately use them, so rejecting everything
/// outside `[A-Za-z0-9$_-]` would rename valid programs for no reason. What
/// this checks is that the *mangling* above leaves nothing behind that the
/// format refuses, which is what the test asserts and what the sixty-case sweep
/// found the one exception to.
///
/// **The non-ASCII clause is not a widening of scope, it is the same two
/// characters.** This predicate read `ch.is_ascii() && ...`, so it agreed with
/// the mangler on every character the mangler handled and was blind to the two
/// it did not -- which is the shape that lets a name reach `d8` with nothing in
/// between saying so. One derivation, asked by both: whatever this rejects, the
/// mangler above replaces.
#[must_use]
pub fn dex_can_spell(name: &str) -> bool {
    !name.is_empty() && !name.chars().any(dex_forbids)
}

/// The one rule `jvm_member_name` applies and `dex_can_spell` checks.
///
/// Split out so the two cannot drift. They did: the mangler grew the zero-width
/// pair and the predicate would have kept answering `true` for a name holding
/// one, which is a guard that passes precisely when it is needed.
fn dex_forbids(ch: char) -> bool {
    if matches!(ch, '\u{200c}' | '\u{200d}') {
        return true;
    }
    ch.is_ascii() && !(ch.is_ascii_alphanumeric() || matches!(ch, '$' | '_' | '-'))
}

/// A class's binary name: the same rule, plus the package this backend owns.
///
/// `nts/gen` for a program's own classes and `nts/rt` for the runtime, so a
/// generated class can never collide with a platform one however a TypeScript
/// file is named.
#[must_use]
pub fn jvm_class_name(package: &str, raw: &str) -> String {
    assert!(
        package
            .split('/')
            .all(|part| !part.is_empty() && !part.contains(['.', ';', '['])),
        "invalid emitted JVM package {package:?}"
    );
    format!("{package}/{}", jvm_member_name(raw))
}

/// Whether `func` is part of the artifact's ABI, and so defined with a
/// symbol other objects link against: exported, published by name
/// (`public_api`), or the resumption of a generator a published function
/// returns -- which the generated header's `<name>_next` calls by name.
///
/// The same answer for both backends, for the reason the name is: the C
/// backend decided it in its `signature` and the LLVM one from `exported`
/// alone, so an
/// exported generator's `counted__resume` linked from C's object and was
/// internal in LLVM's.
#[must_use]
pub fn is_public(program: &nts_core::hir::Program, func: &nts_core::hir::Func) -> bool {
    let published = |name: &str| {
        program
            .public_api
            .iter()
            .any(|(published, _)| published == name)
    };
    func.exported
        || published(&func.name)
        || program
            .generators
            .iter()
            .any(|generator| generator.resume == func.name && published(&generator.constructor))
}

#[cfg(test)]
mod jvm_tests {
    use super::*;

    #[test]
    fn the_characters_the_format_forbids_are_the_only_ones_replaced() {
        // `@` was preserved here until `d8` refused a field carrying one.
        assert_eq!(jvm_member_name("resolve@win32"), "resolve$win32");
    }

    /// The ratchet the one-character fix is worth less than.
    ///
    /// `@` was found by dexing sixty programs, which is a test of the sixty
    /// rather than of the rule. This asserts the rule: whatever ASCII a raw
    /// name arrives carrying, what comes out can be spelled in a dex file. A
    /// seventh forbidden character added to the mangler's `match` is then a
    /// green test rather than a program that verifies and cannot ship.
    ///
    /// **Its population is ASCII and that is the whole of its claim**, which is
    /// what let the zero-width pair through for as long as it did. See
    /// `the_zero_width_pair_is_distinct_and_other_letters_keep_their_names`.
    #[test]
    fn every_mangled_ascii_name_can_be_spelled_in_dex() {
        for byte in 0x20..=0x7eu8 {
            let ch = char::from(byte);
            let raw = format!("a{ch}b");
            let mangled = jvm_member_name(&raw);
            assert!(
                dex_can_spell(&mangled),
                "`{raw}` mangles to `{mangled}`, which d8 refuses -- \
                 add {ch:?} to jvm_member_name",
            );
        }
        // The shapes this compiler actually emits, named rather than left to
        // the sweep above to cover incidentally.
        for raw in [
            "__@kCount@2",
            "Benchmark#benchmark",
            "module#init",
            "resolve@win32",
        ] {
            assert!(dex_can_spell(&jvm_member_name(raw)), "{raw}");
        }
    }

    /// The two characters outside ASCII that DEX refuses and TypeScript allows.
    ///
    /// `every_mangled_ascii_name_can_be_spelled_in_dex` above sweeps `0x20..=0x7e`
    /// and is the reason these went unnoticed: **its population is its claim**,
    /// and the claim was about ASCII. `SimpleName` is a list of ranges rather
    /// than a rule, and `U+2010..U+2027` picks up after `U+00a1..U+1fff`, so
    /// everything from `U+2000` to `U+200f` falls outside it. ECMAScript reaches
    /// into that gap deliberately: `IdentifierPart` is `ID_Continue` *plus* ZWNJ
    /// and ZWJ.
    ///
    /// Intersecting the two sets over all 1.1 million codepoints gives these two
    /// and nothing else, so the pair is the whole population and not a sample.
    /// Both were confirmed against `d8` rather than read off the specification --
    /// a field `a<ZWJ>b` is refused with "cannot be represented in dex format"
    /// while `a<U+3042>b` in the same class file is accepted, which is also the
    /// control for the arm below.
    #[test]
    fn the_zero_width_pair_is_distinct_and_other_letters_keep_their_names() {
        for (ch, encoded) in [
            ('\u{200c}', "a\u{00a2}u200c$b"),
            ('\u{200d}', "a\u{00a2}u200d$b"),
        ] {
            let raw = format!("a{ch}b");
            assert!(!dex_can_spell(&raw), "{ch:?} reached d8 unmangled");
            assert_eq!(jvm_member_name(&raw), encoded, "{ch:?} was not escaped");
        }
        // The control, and the reason this is two characters and not "non-ASCII":
        // `SimpleName` admits large unicode ranges, so mangling those would
        // rename valid programs for a constraint that does not exist.
        for ch in ['\u{3042}', '\u{00e9}', '\u{3b1}', '\u{10400}'] {
            let raw = format!("a{ch}b");
            assert!(
                dex_can_spell(&raw),
                "{ch:?} is in SimpleName and was rejected"
            );
            assert_eq!(
                jvm_member_name(&raw),
                raw,
                "{ch:?} was renamed for no reason"
            );
        }
    }

    #[test]
    fn joiners_do_not_alias_dollars_or_literal_escape_spellings() {
        let inputs = [
            "$\u{200c}",
            "$\u{200d}",
            "$$",
            "$u200c$",
            "$u200d$",
            "$\u{00a2}u200c$",
            "$\u{00a2}u200d$",
            "$\u{00a2}\u{00a2}u200c$",
            "a\u{200c}\u{200d}b",
            "a\u{200d}\u{200c}b",
        ];
        let mut names = std::collections::BTreeSet::new();
        for raw in inputs {
            let name = jvm_member_name(raw);
            assert!(dex_can_spell(&name), "{raw:?} -> {name:?}");
            assert!(names.insert(name), "{raw:?} aliases another input");
        }
        assert_eq!(
            jvm_member_name("$\u{00a2}u200d$"),
            "$\u{00a2}\u{00a2}u200d$"
        );
    }

    #[test]
    fn public_ascii_and_existing_synthetic_spellings_stay_stable() {
        for (raw, expected) in [
            ("$", "$"),
            ("$$", "$$"),
            ("$a", "$a"),
            ("_count", "_count"),
            ("$u200d$", "$u200d$"),
            ("module#init", "module$init"),
            ("Class#method", "Class$method"),
            ("resolve@win32", "resolve$win32"),
        ] {
            assert_eq!(jvm_member_name(raw), expected);
        }
    }

    #[test]
    #[should_panic(expected = "invalid emitted JVM member name")]
    fn an_empty_jvm_name_still_fails_the_guard() {
        let _ = jvm_member_name("");
    }

    #[test]
    fn dex_can_spell_is_about_the_mangling_and_not_a_dex_validator() {
        // What it must reject: exactly what the mangler exists to remove.
        assert!(!dex_can_spell("__@kCount@2"));
        assert!(!dex_can_spell("a.b"));
        assert!(!dex_can_spell(""));
        // What it must not reject, because SimpleName admits it and a
        // TypeScript identifier may legitimately be spelled this way.
        assert!(dex_can_spell("\u{3b1}\u{3b2}"));
        assert!(dex_can_spell("__$kCount$2"));
        // `-` is in SimpleName, but it is not in this mangler's output set:
        // the predicate is about what d8 accepts, not about what we emit.
        assert!(dex_can_spell("a-b"));
        assert_eq!(jvm_member_name("module#init"), "module$init");
        assert_eq!(jvm_member_name("a/b.c;d[e"), "a$b$c$d$e");
    }

    #[test]
    fn a_java_keyword_is_a_perfectly_good_method_name() {
        // The point of not reusing `c_identifier`: these need no escaping on a
        // machine that never sees Java source.
        for name in ["int", "class", "new", "double", "div"] {
            assert_eq!(jvm_member_name(name), name);
        }
    }

    #[test]
    fn a_class_is_packaged_where_nothing_platform_can_collide() {
        assert_eq!(jvm_class_name("nts/gen", "Point"), "nts/gen/Point");
    }

    /// The package is the caller's, and the member rule still applies inside it.
    ///
    /// **Both halves, because the package arriving is not the same as the name
    /// being mangled.** A product declaring `javaPackage: "com.acme.sdk"` gets
    /// its classes there, and a TypeScript name needing rescue still gets it --
    /// passing the package through and dropping the mangling would look correct
    /// in the common case and emit an unspellable class in the one that matters.
    #[test]
    fn a_named_package_carries_the_member_rule_with_it() {
        assert_eq!(
            jvm_class_name("com/acme/sdk", "Point"),
            "com/acme/sdk/Point"
        );
        assert_eq!(
            jvm_class_name("com/acme/sdk", "a/b.c"),
            "com/acme/sdk/a$b$c"
        );
    }

    /// A name libc also declares is escaped, and the failure it prevents is a
    /// wrong answer rather than a build error.
    ///
    /// `runtime/node/fs` exports `access`. The generated addon emitted
    /// `access(a0, a1)`, a module header pulled `<unistd.h>` in, and the call
    /// bound to POSIX `access(2)` -- an `NtsString *` where a `const char *`
    /// belongs. No refusal, no clang error, the addon links and loads and
    /// returns plausible numbers. The control that settles it is renaming the
    /// export: the same binding as `probeAccess` agrees with node, as `access`
    /// it answers 0 for every input.
    #[test]
    fn a_name_libc_declares_cannot_become_the_emitted_symbol() {
        for name in [
            "access", "open", "read", "write", "close", "link", "unlink", "rename", "stat",
            "truncate", "mkdir", "rmdir", "connect", "listen", "bind", "send", "socket", "exit",
            "time",
        ] {
            assert_eq!(
                c_identifier(name),
                format!("{name}_"),
                "`{name}` is declared by a header this compiler's output includes",
            );
        }
    }

    /// `{ "": n }` is an ordinary property, so the empty name is spelled like
    /// any other and shares its spelling with none.
    #[test]
    fn the_empty_name_has_a_spelling_of_its_own() {
        assert_eq!(c_identifier(""), "_");
        let near = [
            "_", "__", "___", "#", ".", "@", "<", ">", "#_", "._", "a", "header", "v0", "\u{200c}",
            "\u{200d}", "__nts_",
        ];
        for name in near {
            assert_ne!(c_identifier(name), c_identifier(""), "{name:?}");
            assert_ne!(c_member(name), c_member(""), "{name:?}");
            assert_ne!(c_private_source(name), c_private_source(""), "{name:?}");
        }
    }

    /// And a name that merely *looks* like one is left alone, because the rule
    /// is about what a linker can confuse rather than about how a name reads.
    #[test]
    fn a_name_no_header_declares_is_left_alone() {
        for name in [
            "probeAccess",
            "openFile",
            "readable",
            "socketPath",
            "timestamp",
        ] {
            assert_eq!(c_identifier(name), name);
        }
    }
}

#[cfg(test)]
mod emitted_name_guards {
    #[test]
    #[expect(
        clippy::unwrap_used,
        reason = "test decodes the checked UTF-8 hex escape"
    )]
    fn private_reserved_source_escape_is_injective_and_reversible() {
        let mut image = std::collections::HashSet::new();
        let alphabet = ["a", "_", "0", "x", "é", "字"];
        for a in alphabet {
            for b in alphabet {
                for prefix in ["__nts_", "__nts_source_"] {
                    let source = format!("{prefix}{a}{b}");
                    let encoded = super::c_private_source(&source);
                    assert!(image.insert(encoded.clone()), "{source}");
                    let bytes: Vec<u8> = encoded
                        .strip_prefix("__nts_source_")
                        .unwrap()
                        .split_once("__")
                        .unwrap()
                        .0
                        .as_bytes()
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|byte| {
                            u8::from_str_radix(std::str::from_utf8(byte).unwrap(), 16).unwrap()
                        })
                        .collect();
                    assert_eq!(String::from_utf8(bytes).unwrap(), source);
                    assert!(encoded.ends_with(&super::c_identifier(&source)));
                    assert_ne!(encoded, source);
                }
            }
        }
        for name in [
            "readable", "register", "errno", "stdout", "main", "printf", "bool",
        ] {
            assert_eq!(super::c_private_source(name), super::c_identifier(name));
        }
    }
    #[test]
    fn generated_and_written_dollar_names_are_valid_target_identifiers() {
        // Clang and LLVM accept dollar identifiers. Refused virtual slots use
        // this existing namespace; it carries identity rather than display text.
        for name in ["nts$refused$Refused$0", "$counter", "written$value"] {
            assert_eq!(super::c_identifier(name), name);
        }
    }

    #[test]
    fn unqualified_unicode_identifier_parts_use_the_member_escape() {
        assert_eq!(super::c_identifier("$\u{200d}"), "$_u200d_");
        assert_eq!(super::c_identifier("$\u{200c}"), "$_u200c_");
        assert_eq!(super::c_identifier("क्"), "क_u094d_");
        assert_eq!(super::c_identifier("_a\u{200d}"), "_a_u200d__");
        assert_ne!(
            super::c_identifier("$\u{200d}"),
            super::c_identifier("$\u{200c}")
        );
    }

    #[test]
    #[should_panic(expected = "invalid emitted C identifier")]
    fn a_display_label_is_not_a_c_symbol() {
        let _ = super::c_identifier("anonymous class");
    }

    #[test]
    fn language_identifiers_and_mangled_members_stay_valid() {
        assert_eq!(super::c_identifier("сложить"), "сложить");
        assert!(!super::c_identifier("Class#@symbol4").contains(['#', '@']));
        assert!(super::dex_can_spell(&super::jvm_member_name("a b.@key")));
    }
}
