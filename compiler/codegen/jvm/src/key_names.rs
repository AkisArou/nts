//! A property key's position in a closed list of names: a switch on the
//! string's own hash, then `equals`. The JVM caches the hash in the string and
//! compares identity first inside `equals`, so a name written in the program
//! costs neither a scan nor a call that is not inlined.
//!
//! One class a list, so that a list looked up at many sites is one method for
//! the JIT to compile and inline.

use std::collections::BTreeMap;

use nts_core::hir::key_names::KeyNames;
use nts_core::hir::{OpKind, Program};
use nts_jvm_emitter::code::{Code, Error, Label};
use nts_jvm_emitter::insn::{self, Compare};
use nts_jvm_emitter::{Class, ClassBuilder, Kind, Pool, VType, access};
use nts_semantic_schema::Origin;

use crate::types::STRING;

const METHOD: &str = "index";
const DESCRIPTOR: &str = "(Ljava/lang/String;)I";

/// The lists the program's bodies look keys up in, each with its number.
#[derive(Debug)]
pub(crate) struct Lists<'a>(BTreeMap<&'a KeyNames, usize>);

impl<'a> Lists<'a> {
    pub(crate) fn placed(program: &'a Program) -> Self {
        let mut lists = BTreeMap::new();
        for func in &program.funcs {
            for &id in func.blocks.iter().flat_map(|block| &block.ops) {
                if let OpKind::KeyIndex { names, .. } = &func.value(id).kind {
                    let next = lists.len();
                    lists.entry(names.as_ref()).or_insert(next);
                }
            }
        }
        Self(lists)
    }

    fn class(package: &str, index: usize) -> String {
        format!("{package}/names/Names{index}")
    }

    /// Replace the string on the stack with its position in `names`.
    pub(crate) fn call(
        &self,
        code: &mut Code,
        pool: &mut Pool,
        origin: &Origin,
        (package, names): (&str, &KeyNames),
    ) {
        let class = Self::class(package, self.0[names]);
        code.invoke_static(origin, pool, &class, METHOD, DESCRIPTOR);
    }

    pub(crate) fn emit(&self, package: &str, origin: &Origin) -> Result<Vec<Class>, Error> {
        self.0
            .iter()
            .map(|(names, index)| class(&Self::class(package, *index), names, origin))
            .collect()
    }
}

/// `String.hashCode`, which the language specifies.
fn hash(units: &[u16]) -> i32 {
    units.iter().fold(0_i32, |hash, &unit| {
        hash.wrapping_mul(31).wrapping_add(i32::from(unit))
    })
}

fn class(name: &str, names: &KeyNames, origin: &Origin) -> Result<Class, Error> {
    let mut builder = ClassBuilder::new(name, "java/lang/Object");
    builder.access = access::PUBLIC | access::SUPER | access::FINAL | access::SYNTHETIC;
    let mut pool = Pool::new();
    let mut code = Code::new(vec![VType::Object(STRING.to_owned())], 1);
    let mut alike: BTreeMap<i32, Vec<usize>> = BTreeMap::new();
    for (position, name) in names.names().iter().enumerate() {
        alike.entry(hash(&name.utf16())).or_default().push(position);
    }
    let missing = code.label();
    let cases: Vec<_> = alike.keys().map(|&hash| (hash, code.label())).collect();
    code.load(origin, Kind::Ref, 0);
    code.invoke_virtual(origin, &mut pool, STRING, "hashCode", "()I");
    let compact =
        !names.fields().is_empty() && dense_switch(&mut code, &mut pool, origin, missing, &cases);
    if !compact {
        code.lookup_switch(origin, missing, &cases);
    }
    for ((_, label), positions) in cases.into_iter().zip(alike.into_values()) {
        code.bind(label);
        for position in positions {
            let next = code.label();
            if compact {
                crate::regexp::load_text(&mut code, &mut pool, origin, &names.names()[position]);
                code.load(origin, Kind::Ref, 0);
            } else {
                code.load(origin, Kind::Ref, 0);
                crate::regexp::load_text(&mut code, &mut pool, origin, &names.names()[position]);
            }
            code.invoke_virtual(origin, &mut pool, STRING, "equals", "(Ljava/lang/Object;)Z");
            code.branch_zero(origin, Compare::Eq, next);
            code.const_int(origin, &mut pool, i32::try_from(position).unwrap_or(-1));
            code.ret(origin, Some(Kind::Int));
            code.bind(next);
        }
        code.goto(origin, missing);
    }
    code.bind(missing);
    code.const_int(origin, &mut pool, -1);
    code.ret(origin, Some(Kind::Int));
    let body = code.finish(&pool)?;
    builder.method(
        access::PUBLIC | access::STATIC,
        METHOD,
        DESCRIPTOR,
        Some(body),
    );
    builder.build(pool)
}

/// Compress the distinct full hashes into a jump table. A key outside the
/// names can also land in a slot, so the selected literal still checks equality.
fn dense_switch(
    code: &mut Code,
    pool: &mut Pool,
    origin: &Origin,
    missing: Label,
    cases: &[(i32, Label)],
) -> bool {
    if !(5..=64).contains(&cases.len()) {
        return false;
    }
    let first = cases.len().next_power_of_two() * 2;
    for size in [first, first * 2] {
        let shift = u32::BITS - size.ilog2();
        for step in 1_u32..=512 {
            let multiplier = step.wrapping_mul(0x9E37_79B9) | 1;
            if let Some(table) = place_cases(cases, missing, size, multiplier, shift) {
                code.const_int(origin, pool, multiplier.cast_signed());
                code.arithmetic(origin, insn::MUL, Kind::Int);
                code.const_int(
                    origin,
                    pool,
                    i32::try_from(shift).expect("an integer shift"),
                );
                code.shift(origin, insn::USHR, Kind::Int);
                code.table_switch(origin, missing, &table);
                return true;
            }
        }
    }
    false
}

fn place_cases(
    cases: &[(i32, Label)],
    missing: Label,
    size: usize,
    multiplier: u32,
    shift: u32,
) -> Option<Vec<Label>> {
    let mut table = vec![missing; size];
    for &(hash, target) in cases {
        let at = (hash.cast_unsigned().wrapping_mul(multiplier) >> shift) as usize;
        if table[at] != missing {
            return None;
        }
        table[at] = target;
    }
    Some(table)
}

#[cfg(test)]
mod tests {
    use super::hash;

    #[test]
    fn the_hash_is_the_one_java_specifies() {
        let of = |text: &str| hash(&text.encode_utf16().collect::<Vec<_>>());
        assert_eq!(of(""), 0);
        assert_eq!(of("Aa"), of("BB"));
        assert_eq!(of("north"), 105_007_365);
    }
}
