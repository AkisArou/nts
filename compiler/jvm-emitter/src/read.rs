//! The class file format, from the other end.
//!
//! # Why this lives in the writer's crate
//!
//! The format is symmetric and the two directions share exactly the thing that
//! is easy to get wrong twice: the constant pool's variable-width entries, and
//! the rule that a `Long` or a `Double` occupies **two** slots. `pool::tag` is
//! one table read by both, so a reader and a writer cannot disagree about what
//! a tag byte means.
//!
//! # What it is for
//!
//! `nts bind` reads a jar and emits `.d.ts` plus a binding table, which is what
//! lets compiled TypeScript call `android.jar` at all. Everything that document
//! needs is in the class file already: names, superclass, interfaces,
//! descriptors, generics in the `Signature` attribute -- which survives erasure
//! -- and nullability in the annotation tables.
//!
//! **Both annotation tables.** `androidx.annotation.Nullable` is
//! `CLASS`-retention, so it lands in `RuntimeInvisibleAnnotations`; a reader
//! that only walks the visible table sees **none** of the 77 `@Nullable` marks
//! on `android.view.View`. That is measured, not supposed, and it is why
//! [`Member::annotations`] merges the two.
//!
//! # What this slice does not do
//!
//! No `Code` attribute: method bodies are not needed to generate bindings, and
//! the escape analysis that would want them is the optional half of one
//! proposal. No `StackMapTable` parsing, for the same reason. Both are additive
//! and neither changes the shape here.

use std::fmt::Write as _;

use crate::pool::tag;
use nts_semantic_schema::JsText;

/// Anything that makes a class file unreadable.
///
/// One variant with a message rather than a taxonomy: every caller does the
/// same thing with it, which is to name the jar entry and move on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub message: String,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

fn fail<T>(message: impl Into<String>) -> Result<T, Error> {
    Err(Error {
        message: message.into(),
    })
}

/// A field or a method. The two differ only in what the descriptor means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub access: u16,
    pub name: String,
    /// The erased descriptor: `(I)Ljava/lang/String;` or `[I`.
    pub descriptor: String,
    /// The `Signature` attribute, which carries generics through erasure.
    /// `Ljava/util/List<Ljava/lang/String;>;` where `descriptor` says
    /// `Ljava/util/List;`.
    pub signature: Option<String>,
    /// Binary names from the `Exceptions` attribute.
    pub throws: Vec<String>,
    /// Every annotation on this member, **visible and invisible merged**, as
    /// binary names. See the module header for why the invisible table is not
    /// optional.
    pub annotations: Vec<String>,
    /// Annotations on each parameter, in declaration order.
    ///
    /// A separate attribute from the member's own, and on `android.view.View`
    /// it is where **most** of the nullability lives: 79 parameter-annotation
    /// sites against 38 member ones. A reader that stops at `annotations`
    /// surfaces `setText(CharSequence)` without knowing the argument may be
    /// null, which is the direction that matters most for a caller.
    pub parameter_annotations: Vec<Vec<String>>,
    /// Present when the field has a `ConstantValue` attribute, which is what
    /// makes a `static final` primitive or `String` inline to an `ldc` instead
    /// of a `getstatic`.
    pub constant: bool,
    /// The constant's value as a TypeScript literal, when this slice could
    /// render one. `None` for a shape the pool holds and this does not read.
    pub constant_value: Option<String>,
    /// The method's bytecode, when it has any.
    ///
    /// `None` for a field, for an `abstract` method and for a `native` one --
    /// and that third case is why an escape analysis over a jar can never be
    /// the whole answer: a great deal of `android.jar` is `native`, and a
    /// method with no body cannot be analysed, only declared.
    pub code: Option<Code>,
}

/// A method's `Code` attribute: enough of it to walk the instructions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Code {
    pub max_stack: u16,
    pub max_locals: u16,
    pub bytes: Vec<u8>,
}

/// One parsed class file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassFile {
    pub major: u16,
    pub minor: u16,
    pub access: u16,
    pub binary_name: String,
    /// Absent only for `java/lang/Object`.
    pub super_name: Option<String>,
    pub interfaces: Vec<String>,
    pub fields: Vec<Member>,
    pub methods: Vec<Member>,
    pub signature: Option<String>,
    pub annotations: Vec<String>,
    /// `(inner, outer)` binary-name pairs from `InnerClasses`, for the entries
    /// that name both. A true inner class's constructor takes its outer
    /// instance as a synthetic first parameter, and this is how the generator
    /// knows which classes those are.
    pub inner_classes: Vec<(String, String)>,
}

/// A cursor that cannot read past the end.
///
/// Every `u1`/`u2`/`u4` goes through here, so a truncated file is an `Error`
/// rather than a panic -- which matters because the inputs are other people's
/// jars.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    fn u1(&mut self) -> Result<u8, Error> {
        let Some(&b) = self.bytes.get(self.at) else {
            return fail("the class file ends inside a value");
        };
        self.at += 1;
        Ok(b)
    }

    fn u2(&mut self) -> Result<u16, Error> {
        Ok(u16::from(self.u1()?) << 8 | u16::from(self.u1()?))
    }

    fn u4(&mut self) -> Result<u32, Error> {
        Ok(u32::from(self.u2()?) << 16 | u32::from(self.u2()?))
    }

    fn skip(&mut self, n: usize) -> Result<(), Error> {
        if self.at + n > self.bytes.len() {
            return fail("the class file ends inside an attribute");
        }
        self.at += n;
        Ok(())
    }

    fn utf8(&mut self, len: usize) -> Result<JsText, Error> {
        if self.at + len > self.bytes.len() {
            return fail("the class file ends inside a string");
        }
        let raw = &self.bytes[self.at..self.at + len];
        self.at += len;
        // A pool entry can hold a string constant as well as a name. Decode
        // modified UTF-8 into its actual code units, including lone surrogates.
        let mut units = Vec::new();
        let mut at = 0;
        while let Some(&first) = raw.get(at) {
            let (width, mut unit) = match first {
                1..=0x7f => (1, u16::from(first)),
                0xc0..=0xdf => (2, u16::from(first & 0x1f)),
                0xe0..=0xef => (3, u16::from(first & 0x0f)),
                _ => return fail("invalid modified UTF-8 in a constant pool entry"),
            };
            for offset in 1..width {
                let Some(&next) = raw.get(at + offset) else {
                    return fail("a modified UTF-8 code unit is truncated");
                };
                if next & 0xc0 != 0x80 {
                    return fail("invalid modified UTF-8 continuation byte");
                }
                unit = (unit << 6) | u16::from(next & 0x3f);
            }
            if (width == 2 && unit != 0 && unit < 0x80) || (width == 3 && unit < 0x800) {
                return fail("overlong modified UTF-8 in a constant pool entry");
            }
            units.push(unit);
            at += width;
        }
        Ok(JsText::from_utf16(units))
    }
}

/// The subset of the pool this reader resolves: everything is looked up by
/// index and only `Utf8` and `Class` are ever dereferenced.
struct Pool {
    utf8: Vec<Option<JsText>>,
    class: Vec<Option<u16>>,
    /// A `ConstantValue`'s value, rendered as the TypeScript literal for it.
    ///
    /// **Kept because the flag alone was a wrong answer that ran.** The
    /// declaration for a `static final int MAX = 512` said "Inlined at the
    /// call site" and then wrote `MAX: number`, so the compiler had a constant
    /// it could not see the value of, folded it to `0`, and the example
    /// printed `0` where Java says `512` -- no diagnostic, no crash, a
    /// different number.
    constant: Vec<Option<String>>,
}

impl Pool {
    fn text(&self, index: u16) -> Result<String, Error> {
        match self.utf8.get(index as usize).and_then(Clone::clone) {
            Some(text) => match text.as_utf8() {
                Some(text) => Ok(text.to_owned()),
                None => fail(format!(
                    "constant pool name at index {index} contains unpaired UTF-16 code units"
                )),
            },
            None => fail(format!("constant pool index {index} is not a Utf8")),
        }
    }

    /// A `Class` entry's binary name, e.g. `java/lang/String`.
    fn class_name(&self, index: u16) -> Result<String, Error> {
        match self.class.get(index as usize).and_then(|it| *it) {
            Some(name) => self.text(name),
            None => fail(format!("constant pool index {index} is not a Class")),
        }
    }
}

/// A `double` as a TypeScript numeric literal.
///
/// Whole values render without a fractional part, because `512.0` in a
/// declaration is the same number and reads as though the width mattered.
/// A value TypeScript cannot spell -- an infinity or a NaN -- gets `None`
/// from the caller rather than a literal that does not parse.
fn literal(value: f64) -> String {
    if value.is_finite() && value.fract() == 0.0 && value.abs() < 9.007_199_254_740_992e15 {
        // Exact by the guard: a finite whole `f64` under 2^53 is an `i64`.
        #[expect(
            clippy::cast_possible_truncation,
            reason = "the guard above is the proof"
        )]
        let whole = value as i64;
        format!("{whole}")
    } else {
        format!("{value}")
    }
}

fn constant_pool(reader: &mut Reader) -> Result<Pool, Error> {
    let count = reader.u2()? as usize;
    let mut utf8 = vec![None; count.max(1)];
    let mut class = vec![None; count.max(1)];
    let mut constant: Vec<Option<String>> = vec![None; count.max(1)];
    let mut string: Vec<Option<u16>> = vec![None; count.max(1)];
    // Local to the parse; a `String` entry is folded into `constant` below and
    // nothing outside this function wants the indirection.

    let mut index = 1usize;
    while index < count {
        let tag = reader.u1()?;
        match tag {
            tag::UTF8 => {
                let len = reader.u2()? as usize;
                utf8[index] = Some(reader.utf8(len)?);
            }
            tag::CLASS => class[index] = Some(reader.u2()?),
            tag::STRING => string[index] = Some(reader.u2()?),
            tag::METHOD_TYPE | tag::MODULE | tag::PACKAGE => reader.skip(2)?,
            tag::METHOD_HANDLE => reader.skip(3)?,
            tag::INTEGER => {
                // JVMS 4.4.4: an Integer entry *is* a signed 32-bit value, so
                // this is a reinterpretation and not a narrowing.
                #[expect(
                    clippy::cast_possible_wrap,
                    reason = "the pool entry is already signed"
                )]
                let value = reader.u4()? as i32;
                constant[index] = Some(value.to_string());
            }
            tag::FLOAT => {
                constant[index] = Some(literal(f64::from(f32::from_bits(reader.u4()?))));
            }
            tag::FIELDREF
            | tag::METHODREF
            | tag::INTERFACE_METHODREF
            | tag::NAME_AND_TYPE
            | tag::DYNAMIC
            | tag::INVOKE_DYNAMIC => reader.skip(4)?,
            tag::LONG => {
                // A `long` is a `bigint` here, so its literal carries the `n`.
                let hi = u64::from(reader.u4()?);
                let lo = u64::from(reader.u4()?);
                #[expect(
                    clippy::cast_possible_wrap,
                    reason = "JVMS 4.4.5: a Long entry is signed"
                )]
                let value = ((hi << 32) | lo) as i64;
                constant[index] = Some(format!("{value}n"));
                index += 1;
            }
            tag::DOUBLE => {
                let hi = u64::from(reader.u4()?);
                let lo = u64::from(reader.u4()?);
                constant[index] = Some(literal(f64::from_bits((hi << 32) | lo)));
                // **The one rule a reader gets wrong first and notices last.**
                // JVMS 4.4.5: a Long or a Double takes two pool slots and the
                // second is unusable. Miss this and every index after the first
                // `long` constant is off by one, which reads as a corrupt file
                // somewhere much later.
                index += 1;
            }
            other => {
                return fail(format!(
                    "unknown constant pool tag {other} at index {index}"
                ));
            }
        }
        index += 1;
    }
    // A `String` constant points at a Utf8 that may come later in the pool,
    // so it is resolved here rather than where it was read.
    for index in 0..constant.len() {
        if let Some(at) = string[index]
            && let Some(Some(text)) = utf8.get(at as usize)
        {
            constant[index] = Some(match text.as_utf8() {
                Some(text) => format!("{text:?}"),
                None => format!(
                    "\"{}\"",
                    text.encode_utf16()
                        .fold(String::new(), |mut escaped, unit| {
                            let _ = write!(escaped, "\\u{unit:04x}");
                            escaped
                        })
                ),
            });
        }
    }
    Ok(Pool {
        utf8,
        class,
        constant,
    })
}

#[cfg(test)]
mod modified_string_tests {
    use super::*;

    #[test]
    fn a_pool_string_round_trips_lone_units_pairs_and_nul_without_loss() {
        let text = JsText::from_utf16(vec![0xd800, 0, 0xd83d, 0xde00, 0xdc00]);
        let mut written = crate::Pool::new();
        let index = written.string_text(&text);
        let mut bytes = written.count().to_be_bytes().to_vec();
        written.write(&mut bytes);
        let read = constant_pool(&mut Reader::new(&bytes)).expect("valid constant pool");
        assert_eq!(
            read.constant[index as usize].as_deref(),
            Some("\"\\ud800\\u0000\\ud83d\\ude00\\udc00\"")
        );
    }
}

/// Everything a member or a class can carry that this slice reads.
#[derive(Default)]
struct Attributes {
    signature: Option<String>,
    throws: Vec<String>,
    annotations: Vec<String>,
    constant: bool,
    constant_value: Option<String>,
    inner_classes: Vec<(String, String)>,
    parameter_annotations: Vec<Vec<String>>,
    code: Option<Code>,
}

fn attributes(reader: &mut Reader, pool: &Pool) -> Result<Attributes, Error> {
    let mut found = Attributes::default();
    let count = reader.u2()?;
    for _ in 0..count {
        let name = pool.text(reader.u2()?)?;
        let length = reader.u4()? as usize;
        let end = reader.at + length;
        match name.as_str() {
            "Signature" => found.signature = Some(pool.text(reader.u2()?)?),
            "ConstantValue" => {
                let at = reader.u2()?;
                found.constant = true;
                found.constant_value = pool.constant.get(at as usize).and_then(Clone::clone);
            }
            "Exceptions" => {
                let n = reader.u2()?;
                for _ in 0..n {
                    found.throws.push(pool.class_name(reader.u2()?)?);
                }
            }
            // Merged deliberately: see the module header. A CLASS-retention
            // `@Nullable` is only in the invisible table.
            "RuntimeVisibleAnnotations" | "RuntimeInvisibleAnnotations" => {
                let n = reader.u2()?;
                for _ in 0..n {
                    found.annotations.push(annotation(reader, pool)?);
                }
            }
            // JVMS 4.7.18. A `u1` parameter count -- not `u2`, and that is the
            // one place this structure differs from every other table here.
            // Merged across visible and invisible for the same reason as above,
            // and unioned per index because a parameter can carry one of each.
            "RuntimeVisibleParameterAnnotations" | "RuntimeInvisibleParameterAnnotations" => {
                let parameters = reader.u1()? as usize;
                if found.parameter_annotations.len() < parameters {
                    found.parameter_annotations.resize(parameters, Vec::new());
                }
                for index in 0..parameters {
                    let n = reader.u2()?;
                    for _ in 0..n {
                        let name = annotation(reader, pool)?;
                        found.parameter_annotations[index].push(name);
                    }
                }
            }
            "Code" => {
                let max_stack = reader.u2()?;
                let max_locals = reader.u2()?;
                let length = reader.u4()? as usize;
                if reader.at + length > reader.bytes.len() {
                    return fail("the Code attribute runs past the end of the class file");
                }
                let bytes = reader.bytes[reader.at..reader.at + length].to_vec();
                // The exception table and the nested attributes are stepped
                // over by the outer `reader.at = end`, which every attribute
                // arm relies on.
                found.code = Some(Code {
                    max_stack,
                    max_locals,
                    bytes,
                });
            }
            "InnerClasses" => {
                let n = reader.u2()?;
                for _ in 0..n {
                    let inner = reader.u2()?;
                    let outer = reader.u2()?;
                    let _name = reader.u2()?;
                    let _access = reader.u2()?;
                    // `outer` is zero for an anonymous or local class, which is
                    // exactly the distinction that decides whether a nested
                    // class is bindable.
                    if outer != 0 {
                        found
                            .inner_classes
                            .push((pool.class_name(inner)?, pool.class_name(outer)?));
                    }
                }
            }
            _ => {}
        }
        // Always resume at the attribute's declared end, whether this reader
        // understood it or not. An attribute it does not know is data to step
        // over, and stepping by the declared length is the only way that stays
        // true for attributes written after this code.
        if end > reader.bytes.len() {
            return fail(format!(
                "attribute `{name}` runs past the end of the class file"
            ));
        }
        reader.at = end;
    }
    Ok(found)
}

/// One `annotation` structure, returning its type's binary name.
///
/// The element-value pairs are walked rather than skipped because they nest,
/// and their lengths are implicit -- an annotation is the one structure in this
/// format that cannot be stepped over by reading a count.
fn annotation(reader: &mut Reader, pool: &Pool) -> Result<String, Error> {
    let descriptor = pool.text(reader.u2()?)?;
    let pairs = reader.u2()?;
    for _ in 0..pairs {
        let _name = reader.u2()?;
        element_value(reader, pool)?;
    }
    // `Lcom/example/Nullable;` -> `com/example/Nullable`
    Ok(descriptor
        .trim_start_matches('L')
        .trim_end_matches(';')
        .to_owned())
}

fn element_value(reader: &mut Reader, pool: &Pool) -> Result<(), Error> {
    let kind = reader.u1()?;
    match kind {
        b'B' | b'C' | b'D' | b'F' | b'I' | b'J' | b'S' | b'Z' | b's' | b'c' => reader.skip(2)?,
        b'e' => reader.skip(4)?,
        b'@' => {
            annotation(reader, pool)?;
        }
        b'[' => {
            let n = reader.u2()?;
            for _ in 0..n {
                element_value(reader, pool)?;
            }
        }
        other => return fail(format!("unknown annotation element tag {}", other as char)),
    }
    Ok(())
}

fn members(reader: &mut Reader, pool: &Pool) -> Result<Vec<Member>, Error> {
    let count = reader.u2()?;
    let mut found = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let access = reader.u2()?;
        let name = pool.text(reader.u2()?)?;
        let descriptor = pool.text(reader.u2()?)?;
        let extra = attributes(reader, pool)?;
        found.push(Member {
            access,
            name,
            descriptor,
            signature: extra.signature,
            throws: extra.throws,
            annotations: extra.annotations,
            parameter_annotations: extra.parameter_annotations,
            constant: extra.constant,
            constant_value: extra.constant_value.clone(),
            code: extra.code,
        });
    }
    Ok(found)
}

/// Parse one class file.
///
/// # Errors
///
/// Every malformed input is an `Error` and none is a panic: the inputs are
/// other people's jars, and `android.jar` alone is several thousand entries.
pub fn class_file(bytes: &[u8]) -> Result<ClassFile, Error> {
    class_file_and_pool(bytes).map(|(class, _)| class)
}

/// Every class the file's constant pool names, in pool order: binary names
/// (`nts/rt/NtsRuntime`), or descriptors for array classes. Whatever the class
/// can load by name is here, so it is what a jar shipped with it must hold.
pub fn class_references(bytes: &[u8]) -> Result<Vec<String>, Error> {
    let (_, pool) = class_file_and_pool(bytes)?;
    pool.class
        .iter()
        .flatten()
        .map(|&name| pool.text(name))
        .collect()
}

fn class_file_and_pool(bytes: &[u8]) -> Result<(ClassFile, Pool), Error> {
    let mut reader = Reader::new(bytes);
    if reader.u4()? != 0xCAFE_BABE {
        return fail("not a class file: the magic number is wrong");
    }
    let minor = reader.u2()?;
    let major = reader.u2()?;
    let pool = constant_pool(&mut reader)?;
    let access = reader.u2()?;
    let binary_name = pool.class_name(reader.u2()?)?;
    let super_index = reader.u2()?;
    // Zero exactly once in any program: `java/lang/Object` has no superclass.
    let super_name = if super_index == 0 {
        None
    } else {
        Some(pool.class_name(super_index)?)
    };

    let interface_count = reader.u2()?;
    let mut interfaces = Vec::with_capacity(interface_count as usize);
    for _ in 0..interface_count {
        interfaces.push(pool.class_name(reader.u2()?)?);
    }

    let fields = members(&mut reader, &pool)?;
    let methods = members(&mut reader, &pool)?;
    let extra = attributes(&mut reader, &pool)?;

    // **A correct parse ends exactly at the last byte**, and checking that is
    // the only handle this reader has on its own constant-pool widths.
    //
    // Those widths are a transcription of JVMS 4.4, and a wrong one for a
    // *known* tag does not fail -- it **desynchronises**. The walk resumes
    // mid-entry, reads a length byte as a tag, and usually finds a plausible
    // one; everything after it is then off, and the reader returns `Ok` with a
    // structure assembled from the wrong offsets. Fewer methods than the class
    // has, a descriptor read from the middle of a string: all of it permissive,
    // none of it an error.
    //
    // The leftover count is a checksum over every width at once, in the same
    // way `escapes::walks_cleanly` is over the instruction table -- and it
    // costs one comparison per class.
    //
    // **Measured, and it is a smaller win than it first looked.** Dropping one
    // member from the count, over `java.base`'s 7,535 classes:
    //
    // ```text
    // correct                     7535 parse
    // sabotaged, with this check    98
    // sabotaged, without it        224
    // ```
    //
    // So most desynchronisation is caught anyway, by an unknown tag or a read
    // past the end -- this adds **126** files that would otherwise have parsed
    // with a method silently missing and no error at all. Worth one comparison,
    // and not the main line of defence, which is what the first reading of these
    // numbers said before the without-the-check arm was run.
    if reader.at != bytes.len() {
        return fail(format!(
            "parsed {} of {} bytes -- a constant pool or attribute width disagrees with this file",
            reader.at,
            bytes.len()
        ));
    }

    Ok((
        ClassFile {
            major,
            minor,
            access,
            binary_name,
            super_name,
            interfaces,
            fields,
            methods,
            signature: extra.signature,
            annotations: extra.annotations,
            inner_classes: extra.inner_classes,
        },
        pool,
    ))
}

/// Allocation targets of each concrete method, resolved from its constant pool.
/// A method with Code and no `new` instructions has an explicit empty list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MethodAllocations {
    pub name: String,
    pub descriptor: String,
    pub classes: Vec<String>,
}

/// Read actual `new` instructions without depending on a disassembler's text.
/// Unknown or truncated instructions fail instead of producing a partial count.
pub fn allocations(bytes: &[u8]) -> Result<Vec<MethodAllocations>, Error> {
    let (class, pool) = class_file_and_pool(bytes)?;
    let mut methods = Vec::new();
    for method in class.methods {
        let Some(code) = method.code else { continue };
        let mut classes = Vec::new();
        let mut at = 0;
        while at < code.bytes.len() {
            let Some(width) = crate::escapes::width(&code.bytes, at) else {
                return fail(format!("{}: unknown instruction at {at}", method.name));
            };
            if width == 0 || at + width > code.bytes.len() {
                return fail(format!("{}: truncated instruction at {at}", method.name));
            }
            if code.bytes[at] == 0xbb {
                let index = u16::from_be_bytes([code.bytes[at + 1], code.bytes[at + 2]]);
                classes.push(pool.class_name(index)?);
            }
            at += width;
        }
        methods.push(MethodAllocations {
            name: method.name,
            descriptor: method.descriptor,
            classes,
        });
    }
    Ok(methods)
}
