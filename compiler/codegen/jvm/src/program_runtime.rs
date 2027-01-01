//! The runtime an emitted program ships: the runtime jar less the classes its
//! own classes never name, and the notices what remains carries.
//!
//! The jar is built ahead of time and holds every runtime class. Matcher
//! scratch and set readers ship when referenced by generated classes.
//! The normalization classes carry the Unicode
//! tables (`NtsNormalizeTables`, about 25 KB, and `NtsNormalizeCompatTables`),
//! which only a program that normalizes reaches. So they come in two groups,
//! and a program ships a group exactly when one of its classes names the
//! group's entry class:
//!
//! - **canonical**: [`NORMALIZE`] (NFC, NFD) and its tables;
//! - **compatibility**: [`NORMALIZE_COMPAT`] (NFKC, NFKD, a form chosen at run
//!   time) and its tables, which build on the canonical group.
//!
//! No class outside a group names it, and the canonical group never names the
//! compatibility one (`runtime_jar.rs` checks both over the built jar), so a
//! class a program ships never refers to one it does not. Whatever ships the
//! Unicode tables also ships their Unicode License V3 text: the jar holds it
//! with the canonical group ([`UNICODE_NOTICE`], put there by
//! `runtime/jvm/build.sh`), so a package built from the jar carries it, and the
//! output holds it beside the jar, at the path a C program's output does.
//!
//! What a program names is read from its class files' constant pools rather
//! than recorded as emission writes calls: the pool is what the JVM resolves,
//! so the selection and the program cannot disagree.

use crate::Emitted;

/// NFC and NFD, over the canonical tables.
pub const NORMALIZE: &str = "nts/rt/NtsNormalize";
/// NFKC, NFKD and a form chosen at run time, over both tables.
pub const NORMALIZE_COMPAT: &str = "nts/rt/NtsNormalizeCompat";
/// Exact string assembly and the text builders that use it.
const TEXT: &str = "nts/rt/NtsText";
pub(crate) const BIGINT_VIEWS: &str = "nts/rt/NtsBigIntViews";
const BIGINT_VIEW_CLASSES: [&str; 3] = [BIGINT_VIEWS, "nts/rt/NtsViewI64", "nts/rt/NtsViewU64"];
pub(crate) const CLAMPED_STORE: &str = "nts/rt/NtsClampedStore";
pub(crate) const JSON_QUOTE: &str = "nts/rt/NtsJsonQuote";

/// The classes of each group, by binary name; a nested class (`Outer$Inner`)
/// belongs with its outer class.
const OPTIONAL_RUNTIME_CLASSES: &[&str] =
    &[CLAMPED_STORE, crate::regexp::SET, crate::regexp::SCRATCH];

const CANONICAL: [&str; 2] = [NORMALIZE, "nts/rt/NtsNormalizeTables"];
const COMPATIBILITY: [&str; 2] = [NORMALIZE_COMPAT, "nts/rt/NtsNormalizeCompatTables"];

/// The group a runtime class belongs to, by binary name (`nts/rt/NtsRuntime`,
/// or a nested `nts/rt/NtsNormalize$Compat`): [`Normalization::None`] for the
/// classes every program ships.
#[must_use]
pub fn group(class: &str) -> Normalization {
    let outer = class.split_once('$').map_or(class, |(outer, _)| outer);
    if CANONICAL.contains(&outer) {
        Normalization::Canonical
    } else if COMPATIBILITY.contains(&outer) {
        Normalization::Compatibility
    } else {
        Normalization::None
    }
}

/// The Unicode License V3 notice: where a program's output carries it, and
/// the jar entry that ships with the canonical group.
pub const UNICODE_NOTICE: &str = "notices/unicode-data/LICENSE";

/// The group a jar entry ships with: a class's [`group`], the canonical one
/// for the tables' notice, and none for the rest.
#[must_use]
pub fn entry_group(entry: &str) -> Normalization {
    if entry == UNICODE_NOTICE {
        return Normalization::Canonical;
    }
    entry
        .strip_suffix(".class")
        .map_or(Normalization::None, group)
}

/// What a program's output holds besides its classes.
#[derive(Debug)]
pub struct ProgramRuntime {
    /// The runtime jar, as `nts-runtime.jar`.
    pub jar: Vec<u8>,
    /// Notice files, by path relative to the output, and their text.
    pub notices: Vec<(&'static str, &'static str)>,
}

/// The normalization groups a program's classes name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Normalization {
    None,
    Canonical,
    Compatibility,
}

/// What `emitted`'s classes name of the normalization groups.
///
/// # Panics
///
/// When an emitted class cannot be read back, which would be an emitter bug.
#[must_use]
pub fn normalization(emitted: &Emitted) -> Normalization {
    RuntimeFeatures::of(emitted).normalization
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum JsonRuntime {
    None,
    Builder,
    /// The quote helper links the builder through an overload's signature.
    Quote,
}

struct RuntimeFeatures {
    normalization: Normalization,
    optional_classes: rustc_hash::FxHashSet<String>,
    json: JsonRuntime,
}

impl RuntimeFeatures {
    fn of(emitted: &Emitted) -> Self {
        let mut features = Self {
            normalization: Normalization::None,
            optional_classes: rustc_hash::FxHashSet::default(),
            json: JsonRuntime::None,
        };
        for class in &emitted.classes {
            let references = nts_jvm_emitter::read::class_references(&class.bytes)
                .unwrap_or_else(|error| panic!("{}: {error:?}", class.binary_name));
            for name in references {
                features.observe(&name);
            }
        }
        features
    }

    fn observe(&mut self, name: &str) {
        match name {
            NORMALIZE_COMPAT => self.normalization = Normalization::Compatibility,
            NORMALIZE => self.normalization = self.normalization.max(Normalization::Canonical),
            name if BIGINT_VIEW_CLASSES.contains(&name) => {
                self.optional_classes
                    .extend(BIGINT_VIEW_CLASSES.map(str::to_owned));
            }
            name if OPTIONAL_RUNTIME_CLASSES.contains(&name) => {
                self.optional_classes.insert(name.to_owned());
            }
            JSON_QUOTE => self.json = JsonRuntime::Quote,
            crate::builder::TEXT_BUILDER => self.json = self.json.max(JsonRuntime::Builder),
            _ => {}
        }
    }

    fn ships(&self, entry: &str, notice: bool) -> bool {
        if entry == UNICODE_NOTICE {
            return notice;
        }
        match entry.strip_suffix(".class") {
            Some(class)
                if OPTIONAL_RUNTIME_CLASSES.contains(&class)
                    || BIGINT_VIEW_CLASSES.contains(&class) =>
            {
                self.optional_classes.contains(class)
            }
            Some(TEXT | crate::builder::TEXT_BUILDER) => self.json != JsonRuntime::None,
            Some(JSON_QUOTE) => self.json == JsonRuntime::Quote,
            _ => entry_group(entry) <= self.normalization,
        }
    }
}

/// The runtime `emitted` ships: [`crate::runtime_jar`] less the groups it does
/// not name, and the Unicode notice when it ships the tables.
///
/// # Panics
///
/// When the runtime jar is not a well-formed zip, which `runtime_jar.rs`
/// rules out for the embedded one.
#[must_use]
pub fn program_runtime(emitted: &Emitted) -> ProgramRuntime {
    let needs = RuntimeFeatures::of(emitted);
    let notice = needs.normalization != Normalization::None || emitted.regexp_unicode_data;
    let jar = select(&crate::runtime_jar(), |entry| needs.ships(entry, notice))
        .unwrap_or_else(|error| panic!("the runtime jar: {error}"));
    let notices = if notice {
        vec![(UNICODE_NOTICE, nts_unicode::LICENSE)]
    } else {
        Vec::new()
    };
    ProgramRuntime { jar, notices }
}

fn u16_at(bytes: &[u8], at: usize) -> Result<u16, String> {
    bytes
        .get(at..at + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .ok_or_else(|| format!("truncated at {at}"))
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32, String> {
    bytes
        .get(at..at + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| format!("truncated at {at}"))
}

const LOCAL: u32 = 0x0403_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const END: u32 = 0x0605_4b50;

/// One central directory entry: its name, its record's bytes, and where its
/// local entry starts.
struct Entry<'a> {
    name: &'a str,
    record: &'a [u8],
    local: usize,
}

/// `jar` less the entries `keep` refuses, by name, each kept entry copied
/// byte for byte (its local header, data and any data descriptor) and the
/// central directory rewritten with their new offsets: no entry is
/// compressed or written here, only selected.
fn select(jar: &[u8], keep: impl Fn(&str) -> bool) -> Result<Vec<u8>, String> {
    // The end record is the last 22 bytes when the archive has no comment,
    // which `jar` never writes; one is refused rather than searched for.
    let end = jar
        .len()
        .checked_sub(22)
        .ok_or("shorter than an end record")?;
    if u32_at(jar, end)? != END || u16_at(jar, end + 20)? != 0 {
        return Err("no end record without a comment at the end".into());
    }
    let count = usize::from(u16_at(jar, end + 10)?);
    let directory = u32_at(jar, end + 16)? as usize;
    if usize::from(u16_at(jar, end + 8)?) != count || directory > end {
        return Err("a split or inconsistent central directory".into());
    }
    let mut entries = Vec::with_capacity(count);
    let mut at = directory;
    for _ in 0..count {
        if u32_at(jar, at)? != CENTRAL {
            return Err(format!("no central directory entry at {at}"));
        }
        let name_length = usize::from(u16_at(jar, at + 28)?);
        let length = 46
            + name_length
            + usize::from(u16_at(jar, at + 30)?)
            + usize::from(u16_at(jar, at + 32)?);
        let name = jar
            .get(at + 46..at + 46 + name_length)
            .and_then(|name| std::str::from_utf8(name).ok())
            .ok_or_else(|| format!("an unreadable entry name at {at}"))?;
        let record = jar
            .get(at..at + length)
            .ok_or("a truncated central directory")?;
        let local = u32_at(jar, at + 42)? as usize;
        if local >= directory || u32_at(jar, local)? != LOCAL {
            return Err(format!("{name}: no local entry at {local}"));
        }
        entries.push(Entry {
            name,
            record,
            local,
        });
        at += length;
    }
    if at != end {
        return Err("the central directory does not end at the end record".into());
    }
    // A local entry runs to the next one, or to the central directory.
    let mut starts: Vec<usize> = entries.iter().map(|entry| entry.local).collect();
    starts.sort_unstable();
    starts.dedup();
    if starts.len() != entries.len() {
        return Err("two entries share a local entry".into());
    }
    let span = |local: usize| {
        let next = starts.partition_point(|&start| start <= local);
        local..starts.get(next).copied().unwrap_or(directory)
    };

    let kept: Vec<&Entry<'_>> = entries.iter().filter(|entry| keep(entry.name)).collect();
    let mut out = Vec::with_capacity(jar.len());
    let mut offsets = Vec::with_capacity(kept.len());
    for entry in &kept {
        offsets.push(u32::try_from(out.len()).map_err(|_| "past 4 GiB")?);
        out.extend_from_slice(&jar[span(entry.local)]);
    }
    let central = u32::try_from(out.len()).map_err(|_| "past 4 GiB")?;
    for (entry, offset) in kept.iter().zip(offsets) {
        let start = out.len();
        out.extend_from_slice(entry.record);
        out[start + 42..start + 46].copy_from_slice(&offset.to_le_bytes());
    }
    let size = u32::try_from(out.len()).map_err(|_| "past 4 GiB")? - central;
    let kept_count = u16::try_from(kept.len()).map_err(|_| "too many entries")?;
    out.extend_from_slice(&END.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&kept_count.to_le_bytes());
    out.extend_from_slice(&kept_count.to_le_bytes());
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&central.to_le_bytes());
    out.extend_from_slice(&[0; 2]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{Normalization, UNICODE_NOTICE, entry_group, select};

    /// The entry names of a jar, read back through its central directory.
    fn names(jar: &[u8]) -> Vec<String> {
        let keep_all = select(jar, |_| true).expect("the jar reads");
        assert_eq!(keep_all, jar, "keeping every entry is the jar itself");
        let end = jar.len() - 22;
        let directory =
            u32::from_le_bytes(jar[end + 16..end + 20].try_into().expect("four bytes")) as usize;
        let mut at = directory;
        let mut names = Vec::new();
        while at < end {
            let field = |offset: usize| {
                usize::from(u16::from_le_bytes([jar[at + offset], jar[at + offset + 1]]))
            };
            names.push(
                String::from_utf8(jar[at + 46..at + 46 + field(28)].to_vec())
                    .expect("a UTF-8 name"),
            );
            at += 46 + field(28) + field(30) + field(32);
        }
        names
    }

    #[test]
    fn each_level_keeps_exactly_its_groups() {
        let jar = crate::RUNTIME_JAR;
        let all = names(jar);
        assert!(
            all.iter().any(|name| name == UNICODE_NOTICE),
            "the jar holds the tables' notice"
        );
        for level in [Normalization::Canonical, Normalization::Compatibility] {
            assert!(
                all.iter().any(|name| entry_group(name) == level),
                "the jar holds the {level:?} group"
            );
        }
        for level in [
            Normalization::None,
            Normalization::Canonical,
            Normalization::Compatibility,
        ] {
            let kept =
                names(&select(jar, |entry| entry_group(entry) <= level).expect("the jar selects"));
            for name in &all {
                assert_eq!(
                    kept.contains(name),
                    entry_group(name) <= level,
                    "{level:?}: {name}"
                );
            }
        }
    }
}
