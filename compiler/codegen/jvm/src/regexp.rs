//! JVM classes for the common literal matcher pool. Each generated descriptor
//! is initialized by its own class, on first evaluation of a literal.
mod search;

use std::collections::BTreeSet;

use nts_codegen_common::regexp::{FoldTable, MatcherIndex, Table};
use nts_core::hir::{
    JsText,
    regexp::{GLOBAL, Matcher, STICKY},
};
use nts_jvm_emitter::code::{Code, Error};
use nts_jvm_emitter::{Class, ClassBuilder, Kind, Pool, VType, access};
use nts_semantic_schema::Origin;

use crate::types::{REGEXP, STRING, STRING_DESCRIPTOR};

const MATCHER: &str = "nts/rt/NtsRegExp$Matcher";
const MATCHER_DESC: &str = "Lnts/rt/NtsRegExp$Matcher;";
pub(crate) const SET: &str = "nts/rt/NtsRegExpSet";
const SET_DESC: &str = "Lnts/rt/NtsRegExpSet;";
pub(crate) const SCRATCH: &str = "nts/rt/NtsRegExpScratch";
const VALUE: &str = "VALUE";

pub(super) fn external(name: &str) -> Option<(&'static str, &'static str, &'static str)> {
    Some(match name {
        "nts_is_regexp" => (crate::types::VALUE, "isRegExp", "(Lnts/rt/NtsValue;)Z"),
        "nts_regexp_new" => (
            REGEXP,
            "literal",
            "(Lnts/rt/NtsRegExp$Matcher;)Lnts/rt/NtsRegExp;",
        ),
        "nts_regexp_test" => (REGEXP, "test", "(Lnts/rt/NtsRegExp;Ljava/lang/String;)Z"),
        "nts_regexp_last_index" => (REGEXP, "lastIndex", "(Lnts/rt/NtsRegExp;)D"),
        "nts_regexp_set_last_index" => (REGEXP, "setLastIndex", "(Lnts/rt/NtsRegExp;D)V"),
        _ => return None,
    })
}

pub(super) fn load(code: &mut Code, pool: &mut Pool, origin: &Origin, package: &str, id: usize) {
    code.get_static(
        origin,
        pool,
        &format!("{package}/regexp/Matcher{id}"),
        VALUE,
        MATCHER_DESC,
    );
}

pub(super) fn emit(
    package: &str,
    index: &MatcherIndex<'_>,
    ids: &BTreeSet<usize>,
    origin: &Origin,
) -> Result<(Vec<Class>, bool), Error> {
    if index.is_empty() {
        return Ok((Vec::new(), false));
    }
    let prefix = format!("{package}/regexp/Matcher");
    let matchers = index.select(ids);
    let mut classes = Vec::new();
    for (id, table) in matchers.tables() {
        classes.push(set_class(package, id, &table, origin)?);
    }
    for table in matchers.fold_tables() {
        classes.push(fold_class(package, table, origin)?);
    }
    for (id, matcher) in matchers.iter() {
        let class = format!("{prefix}{id}");
        let mut builder = ClassBuilder::new(&class, MATCHER);
        builder.access = access::PUBLIC | access::SUPER | access::FINAL | access::SYNTHETIC;
        let mut pool = Pool::new();
        add_matcher_storage(&mut builder, &mut pool, origin, &class, matcher)?;
        search::emit(
            package,
            origin,
            &class,
            &matchers,
            (id, matcher),
            &mut pool,
            &mut builder,
        )?;
        classes.push(builder.build(pool)?);
    }
    Ok((classes, matchers.prints_unicode_data()))
}

fn add_matcher_storage(
    builder: &mut ClassBuilder,
    pool: &mut Pool,
    origin: &Origin,
    class: &str,
    matcher: &Matcher,
) -> Result<(), Error> {
    let mut constructor = Code::new(vec![VType::Object(class.to_owned())], 1);
    constructor.load(origin, Kind::Ref, 0);
    constructor.const_int(
        origin,
        pool,
        i32::from(matcher.flags & (GLOBAL | STICKY) != 0),
    );
    load_text(&mut constructor, pool, origin, &matcher.display_text());
    constructor.invoke_special(origin, pool, MATCHER, "<init>", "(ZLjava/lang/String;)V");
    constructor.ret(origin, None);
    builder.method(
        access::PRIVATE,
        "<init>",
        "()V",
        Some(constructor.finish(pool)?),
    );
    builder.field(
        access::PUBLIC | access::STATIC | access::FINAL,
        VALUE,
        MATCHER_DESC,
    );
    let mut init = Code::new(Vec::new(), 0);
    init.new_object(origin, pool, class);
    init.dup(origin);
    init.invoke_special(origin, pool, class, "<init>", "()V");
    init.put_static(origin, pool, class, VALUE, MATCHER_DESC);
    init.ret(origin, None);
    builder.method(access::STATIC, "<clinit>", "()V", Some(init.finish(pool)?));
    Ok(())
}

pub(super) fn load_set(
    code: &mut Code,
    pool: &mut Pool,
    origin: &Origin,
    package: &str,
    id: usize,
) {
    code.get_static(
        origin,
        pool,
        &format!("{package}/regexp/Set{id}"),
        VALUE,
        SET_DESC,
    );
}

fn set_class(package: &str, id: usize, table: &Table, origin: &Origin) -> Result<Class, Error> {
    let class = format!("{package}/regexp/Set{id}");
    data_class(&class, SET_DESC, origin, |code, pool| {
        code.new_object(origin, pool, SET);
        code.dup(origin);
        let pages = JsText::from_utf16(table.pages.iter().copied().map(u16::from).collect());
        code.const_text(origin, pool, &pages);
        let blocks = table.blocks.iter().flatten().flat_map(|&word| {
            let bytes = word.to_be_bytes();
            [0, 2, 4, 6].map(|at| u16::from_be_bytes([bytes[at], bytes[at + 1]]))
        });
        code.const_text(origin, pool, &JsText::from_utf16(blocks.collect()));
        let ranges = table.supplementary.iter().flat_map(|&(lo, hi)| [lo, hi]);
        load_packed_ints(code, pool, origin, ranges);
        code.const_int(origin, pool, singleton_prefilter(table));
        code.invoke_special(
            origin,
            pool,
            SET,
            "<init>",
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;I)V",
        );
    })
}

/// A one-unit prefilter can use the JVM's String.indexOf intrinsic.
fn singleton_prefilter(table: &Table) -> i32 {
    if let Some(needles) = &table.needles
        && let [unit] = needles.as_slice()
        && table.prefilter
        && table.pages[1..]
            .iter()
            .all(|&page| table.blocks[usize::from(page)] == [0; 4])
    {
        return i32::from(*unit);
    }
    -1
}

pub(super) fn load_fold(
    code: &mut Code,
    pool: &mut Pool,
    origin: &Origin,
    package: &str,
    table: &FoldTable,
) {
    code.get_static(
        origin,
        pool,
        &format!("{package}/regexp/{}", table.symbol),
        VALUE,
        "[I",
    );
}

fn fold_class(package: &str, table: &FoldTable, origin: &Origin) -> Result<Class, Error> {
    data_class(
        &format!("{package}/regexp/{}", table.symbol),
        "[I",
        origin,
        |code, pool| {
            let entries = table.ranges.iter().flat_map(|range| {
                [
                    range.first,
                    range.last,
                    range.step,
                    u32::from_be_bytes(range.delta.to_be_bytes()),
                ]
            });
            load_packed_ints(code, pool, origin, entries);
            code.invoke_static(origin, pool, SET, "decodeInts", "(Ljava/lang/String;)[I");
        },
    )
}

fn load_packed_ints(
    code: &mut Code,
    pool: &mut Pool,
    origin: &Origin,
    values: impl Iterator<Item = u32>,
) {
    let text = JsText::from_utf16(
        values
            .flat_map(|value| {
                let [a, b, c, d] = value.to_be_bytes();
                [u16::from_be_bytes([a, b]), u16::from_be_bytes([c, d])]
            })
            .collect(),
    );
    load_text(code, pool, origin, &text);
}

pub(crate) fn load_text(code: &mut Code, pool: &mut Pool, origin: &Origin, text: &JsText) {
    let limit = usize::from(u16::MAX);
    if Pool::string_text_length(text) <= limit {
        code.const_text(origin, pool, text);
        return;
    }

    // A code unit takes at most three bytes in classfile modified UTF-8.
    // Rejoin oversized text once at class initialization.
    let units = text.utf16();
    let chunks = units.chunks(limit / 3);
    code.const_string(origin, pool, "");
    code.const_int(
        origin,
        pool,
        i32::try_from(chunks.len()).expect("chunk count fits a JVM array"),
    );
    code.new_array(origin, pool, STRING_DESCRIPTOR);
    for (index, chunk) in chunks.enumerate() {
        code.dup(origin);
        code.const_int(
            origin,
            pool,
            i32::try_from(index).expect("chunk index fits a JVM array"),
        );
        code.const_text(origin, pool, &JsText::from_utf16(chunk.to_vec()));
        code.array_store(origin, STRING_DESCRIPTOR);
    }
    code.invoke_static(
        origin,
        pool,
        STRING,
        "join",
        "(Ljava/lang/CharSequence;[Ljava/lang/CharSequence;)Ljava/lang/String;",
    );
}

fn data_class(
    class: &str,
    descriptor: &str,
    origin: &Origin,
    value: impl FnOnce(&mut Code, &mut Pool),
) -> Result<Class, Error> {
    let mut builder = ClassBuilder::new(class, "java/lang/Object");
    builder.access = access::SUPER | access::FINAL | access::SYNTHETIC;
    builder.field(access::STATIC | access::FINAL, VALUE, descriptor);
    let mut pool = Pool::new();
    let mut init = Code::new(Vec::new(), 0);
    value(&mut init, &mut pool);
    init.put_static(origin, &mut pool, class, VALUE, descriptor);
    init.ret(origin, None);
    builder.method(access::STATIC, "<clinit>", "()V", Some(init.finish(&pool)?));
    builder.build(pool)
}
