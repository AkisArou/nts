//! JVM data carriers have bounded pools and a bounded initializer per class.
//! The per-evaluation builder uses the same typed layout decisions as an
//! ordinary allocation, and assembles each child before publishing its slot.

use crate::body::{Emitter, refuse};
use crate::types::{self, ArrayGrowth, Shape};
use nts_core::hir::literal_data::{Array, Item, NumberData, Plan};
use nts_core::hir::{Func, ValueId};
use nts_diagnostics::Diagnostic;
use nts_jvm_emitter::code::{Code, Error};
use nts_jvm_emitter::{Class, ClassBuilder, Compare, Kind, Pool, VType, access, insn};
use nts_semantic_schema::Origin;

const CHUNK_BYTES: usize = 16_384;
const CHUNKS_PER_CLASS: usize = 256;
const SHARD_BYTES: usize = CHUNK_BYTES * CHUNKS_PER_CLASS;
const BUFFER: &str = "java/nio/ByteBuffer";

fn class_name(emitter: &Emitter<'_>, root: ValueId) -> String {
    format!(
        "{}/literal/Builder${}${}",
        emitter.shape.package,
        crate::body::method_name(&emitter.func.name),
        root.0,
    )
}

pub(super) fn fits(shape: Shape<'_>, func: &Func, plan: &Plan) -> bool {
    plan.data.len() < i32::MAX as usize && matching_growth(shape, func, &plan.array)
}

fn matching_growth(shape: Shape<'_>, func: &Func, array: &Array) -> bool {
    let growth = shape.value(func, array.sample).array_growth;
    growth != ArrayGrowth::Mixed
        && array
            .allocations
            .iter()
            .all(|&id| shape.value(func, id).array_growth == growth)
        && match &array.item {
            Some(Item::Array(child)) => matching_growth(shape, func, child),
            _ => true,
        }
}

fn descriptor(emitter: &Emitter<'_>, root: ValueId) -> Result<String, Diagnostic> {
    let shape = emitter.shape.value(emitter.func, root);
    types::descriptor(shape, emitter.ty(root))
        .ok_or_else(|| refuse(emitter.func, "a literal array with no JVM representation"))
}

pub(super) fn construct(
    emitter: &Emitter<'_>,
    code: &mut Code,
    pool: &mut Pool,
    root: ValueId,
) -> Result<(), Diagnostic> {
    let origin = &emitter.func.value(root).origin;
    code.invoke_static(
        origin,
        pool,
        &class_name(emitter, root),
        "build",
        &format!("(){}", descriptor(emitter, root)?),
    );
    if let Some(slot) = emitter.slot(root) {
        code.store(origin, Kind::Ref, slot);
    } else {
        code.pop(origin, 1);
    }
    Ok(())
}

pub(super) fn classes(emitter: &Emitter<'_>) -> Result<Vec<Class>, Diagnostic> {
    let mut classes = Vec::new();
    for plan in &emitter.literal_data.sites {
        let name = class_name(emitter, plan.root);
        let origin = &emitter.func.value(plan.root).origin;
        let mut builder = generated_class(&name);
        builder.access |= access::PUBLIC;
        let mut pool = Pool::new();
        let render = |error| refuse(emitter.func, &format!("a literal data class: {error}"));
        if !plan.data.is_empty() {
            storage(
                &mut builder,
                &mut pool,
                origin,
                &name,
                &plan.data,
                &mut classes,
            )
            .map_err(render)?;
        }
        let body = body(emitter, &mut pool, plan, origin, &name)?;
        builder.method(
            access::PUBLIC | access::STATIC | access::SYNTHETIC,
            "build",
            format!("(){}", descriptor(emitter, plan.root)?),
            Some(body),
        );
        classes.push(builder.build(pool).map_err(render)?);
    }
    Ok(classes)
}

fn generated_class(name: &str) -> ClassBuilder {
    let mut builder = ClassBuilder::new(name, "java/lang/Object");
    builder.access = access::SUPER | access::FINAL | access::SYNTHETIC;
    builder
}

fn storage(
    builder: &mut ClassBuilder,
    pool: &mut Pool,
    origin: &Origin,
    name: &str,
    data: &[u8],
    classes: &mut Vec<Class>,
) -> Result<(), Error> {
    builder.field(
        access::PRIVATE | access::STATIC | access::FINAL,
        "DATA",
        "[B",
    );
    let mut code = Code::new(Vec::new(), 0);
    code.const_int(
        origin,
        pool,
        i32::try_from(data.len()).expect("checked data length"),
    );
    code.new_array(origin, pool, "B");
    for (index, bytes) in data.chunks(SHARD_BYTES).enumerate() {
        let shard = format!("{name}$Data{index}");
        let offset = index * SHARD_BYTES;
        classes.push(data_class(origin, &shard, bytes, offset)?);
        code.dup(origin);
        code.invoke_static(origin, pool, &shard, "fill", "([B)V");
    }
    code.put_static(origin, pool, name, "DATA", "[B");
    code.ret(origin, None);
    builder.method(access::STATIC, "<clinit>", "()V", Some(code.finish(pool)?));
    Ok(())
}

fn data_class(origin: &Origin, name: &str, data: &[u8], offset: usize) -> Result<Class, Error> {
    let mut builder = generated_class(name);
    let mut pool = Pool::new();
    let mut code = Code::new(vec![VType::Object("[B".to_owned())], 1);
    for (index, chunk) in data.chunks(CHUNK_BYTES).enumerate() {
        let text: String = chunk.iter().copied().map(char::from).collect();
        let at = i32::try_from(offset + index * CHUNK_BYTES).expect("checked data offset");
        code.const_string(origin, &mut pool, &text);
        code.get_static(
            origin,
            &mut pool,
            "java/nio/charset/StandardCharsets",
            "ISO_8859_1",
            "Ljava/nio/charset/Charset;",
        );
        code.invoke_virtual(
            origin,
            &mut pool,
            "java/lang/String",
            "getBytes",
            "(Ljava/nio/charset/Charset;)[B",
        );
        code.const_int(origin, &mut pool, 0);
        code.load(origin, Kind::Ref, 0);
        code.const_int(origin, &mut pool, at);
        code.const_int(
            origin,
            &mut pool,
            i32::try_from(chunk.len()).expect("bounded chunk"),
        );
        code.invoke_static(
            origin,
            &mut pool,
            "java/lang/System",
            "arraycopy",
            "(Ljava/lang/Object;ILjava/lang/Object;II)V",
        );
    }
    code.ret(origin, None);
    builder.method(access::STATIC, "fill", "([B)V", Some(code.finish(&pool)?));
    builder.build(pool)
}

struct Slots {
    index: u16,
    length: u16,
    result: u16,
    child: Option<Box<Self>>,
}

fn locals(
    emitter: &Emitter<'_>,
    array: &Array,
    result: &mut Vec<VType>,
) -> Result<Slots, Diagnostic> {
    let at = u16::try_from(result.len()).expect("literal nesting is bounded");
    let class = nts_jvm_emitter::descriptor::class_operand(&descriptor(emitter, array.sample)?);
    result.extend([VType::Integer, VType::Integer, VType::Object(class)]);
    let child = match &array.item {
        Some(Item::Array(child)) => Some(Box::new(locals(emitter, child, result)?)),
        _ => None,
    };
    Ok(Slots {
        index: at,
        length: at + 1,
        result: at + 2,
        child,
    })
}

fn body(
    emitter: &Emitter<'_>,
    pool: &mut Pool,
    plan: &Plan,
    origin: &Origin,
    class: &str,
) -> Result<nts_jvm_emitter::Body, Diagnostic> {
    let mut types = vec![VType::Object(BUFFER.to_owned())];
    let slots = locals(emitter, &plan.array, &mut types)?;
    let max = u16::try_from(types.len()).expect("literal nesting is bounded");
    let mut code = Code::new(types, max);
    code.initialize_locals(origin, 0);
    if !plan.data.is_empty() {
        code.get_static(origin, pool, class, "DATA", "[B");
        code.invoke_static(origin, pool, BUFFER, "wrap", "([B)Ljava/nio/ByteBuffer;");
        code.get_static(
            origin,
            pool,
            "java/nio/ByteOrder",
            "LITTLE_ENDIAN",
            "Ljava/nio/ByteOrder;",
        );
        code.invoke_virtual(
            origin,
            pool,
            BUFFER,
            "order",
            "(Ljava/nio/ByteOrder;)Ljava/nio/ByteBuffer;",
        );
        code.store(origin, Kind::Ref, 0);
    }
    Builder {
        emitter,
        origin,
        code: &mut code,
        pool,
    }
    .array(&plan.array, &slots)?;
    code.load(origin, Kind::Ref, slots.result);
    code.ret(origin, Some(Kind::Ref));
    code.finish(pool)
        .map_err(|error| refuse(emitter.func, &format!("a literal builder: {error}")))
}

struct Builder<'a, 'e> {
    emitter: &'a Emitter<'e>,
    origin: &'a Origin,
    code: &'a mut Code,
    pool: &'a mut Pool,
}

impl Builder<'_, '_> {
    fn array(&mut self, array: &Array, slots: &Slots) -> Result<(), Diagnostic> {
        let ty = self.emitter.ty(array.sample);
        let growth = self
            .emitter
            .shape
            .value(self.emitter.func, array.sample)
            .array_growth;
        let class = if growth == ArrayGrowth::Growable {
            Some(self.emitter.growable_class(ty)?)
        } else {
            None
        };
        let (element, kind) = if class.is_some() {
            self.emitter.growable_element(ty)?
        } else {
            let element = self.emitter.element_descriptor(ty)?;
            let kind = Kind::of(&element).expect("verified array descriptor");
            (element, kind)
        };
        self.allocate(array, slots, class.as_deref(), &element);
        let Some(item) = &array.item else {
            return Ok(());
        };
        let origin = self.origin;
        let head = self.code.label();
        let end = self.code.label();
        self.code.const_int(origin, self.pool, 0);
        self.code.store(origin, Kind::Int, slots.index);
        self.code.bind(head);
        self.code.load(origin, Kind::Int, slots.index);
        self.code.load(origin, Kind::Int, slots.length);
        self.code.branch_int(origin, Compare::Ge, end);
        if let (Item::Array(child), Some(slots)) = (item, &slots.child) {
            self.array(child, slots)?;
        }
        self.code.load(origin, Kind::Ref, slots.result);
        self.code.load(origin, Kind::Int, slots.index);
        match item {
            Item::Array(_) => {
                let child = slots.child.as_ref().expect("array item locals");
                self.code.load(origin, Kind::Ref, child.result);
            }
            Item::Number(data) => self.number(*data, kind),
        }
        if let Some(class) = class {
            self.code.invoke_static(
                origin,
                self.pool,
                &class,
                "set",
                &format!("(L{class};I{element})V"),
            );
        } else {
            self.code.array_store(origin, &element);
        }
        self.code.load(origin, Kind::Int, slots.index);
        self.code.const_int(origin, self.pool, 1);
        self.code.arithmetic(origin, insn::ADD, Kind::Int);
        self.code.store(origin, Kind::Int, slots.index);
        self.code.goto(origin, head);
        self.code.bind(end);
        Ok(())
    }

    fn allocate(&mut self, array: &Array, slots: &Slots, class: Option<&str>, element: &str) {
        if let Some(length) = array.fixed_length {
            self.code.const_int(
                self.origin,
                self.pool,
                i32::try_from(length).expect("valid array length"),
            );
        } else {
            self.read("getInt", "()I");
        }
        self.code.store(self.origin, Kind::Int, slots.length);
        self.code.load(self.origin, Kind::Int, slots.length);
        if let Some(class) = class {
            self.code.invoke_static(
                self.origin,
                self.pool,
                class,
                "of",
                &format!("(I)L{class};"),
            );
        } else {
            self.code.new_array(self.origin, self.pool, element);
        }
        self.code.store(self.origin, Kind::Ref, slots.result);
    }

    fn read(&mut self, method: &str, descriptor: &str) {
        self.code.load(self.origin, Kind::Ref, 0);
        self.code
            .invoke_virtual(self.origin, self.pool, BUFFER, method, descriptor);
    }

    fn number(&mut self, data: NumberData, want: Kind) {
        let have = match data {
            NumberData::Float => {
                self.read("getDouble", "()D");
                Kind::Double
            }
            NumberData::Integer { bytes, signed } => self.integer(bytes, signed),
        };
        crate::ops::convert_kind(self.code, self.origin, have, want)
            .expect("numeric literal conversion");
    }

    fn integer(&mut self, bytes: u8, signed: bool) -> Kind {
        let (method, desc, class, conversion, converted) = match bytes {
            1 => ("get", "()B", "java/lang/Byte", "toUnsignedInt", "(B)I"),
            2 => (
                "getShort",
                "()S",
                "java/lang/Short",
                "toUnsignedInt",
                "(S)I",
            ),
            4 => (
                "getInt",
                "()I",
                "java/lang/Integer",
                "toUnsignedLong",
                "(I)J",
            ),
            _ => {
                self.read("getLong", "()J");
                return Kind::Long;
            }
        };
        self.read(method, desc);
        if !signed {
            self.code
                .invoke_static(self.origin, self.pool, class, conversion, converted);
        }
        if bytes == 4 && !signed {
            Kind::Long
        } else {
            Kind::Int
        }
    }
}
