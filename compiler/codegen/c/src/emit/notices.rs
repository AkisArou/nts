//! Components carry their sources and full notices through one selection.
//! Replacing an optional component replaces the whole group, including notices.
//!
//! The catalog selects components and ships the private runtime fragments
//! from their inventory. A file's contents are rendered only for a program
//! that reaches it. Generated Unicode tables
//! run to hundreds of kilobytes, so asking which files exist (as a reused
//! output's cleanup does) reads names alone.

use super::{Support, UnicodeNeeds, support::runtime_files};

/// When a catalogued file travels with a program.
#[derive(Clone, Copy)]
enum Reach {
    Always,
    /// Any Unicode helper: the shared header.
    Unicode,
    /// Any UCD-derived data: the Unicode data notice. Case conversion,
    /// normalization and `RegExp` property sets print tables from the same UCD
    /// model, under one notice.
    UnicodeData,
    Case,
    Normalization,
}

impl Reach {
    fn reached(self, needs: UnicodeNeeds) -> bool {
        match self {
            Self::Always => true,
            Self::Unicode => needs.helpers(),
            Self::UnicodeData => needs.any(),
            Self::Case => needs.case(),
            Self::Normalization => needs.normalization(),
        }
    }
}

struct Catalogued {
    name: &'static str,
    /// Rendered only once the file is reached.
    contents: fn(UnicodeNeeds) -> &'static str,
    compiled: bool,
    reach: Reach,
}

const fn file(
    name: &'static str,
    contents: fn(UnicodeNeeds) -> &'static str,
    compiled: bool,
    reach: Reach,
) -> Catalogued {
    Catalogued {
        name,
        contents,
        compiled,
        reach,
    }
}

/// In output order: each component's sources, then its notices.
static CATALOG: [Catalogued; 14] = [
    // The runtime. Apache-2.0 WITH LLVM-exception exempts embedded nts
    // runtime code from program notice files; third-party groups keep their
    // terms.
    file(
        super::RUNTIME_HEADER_NAME,
        |_| super::RUNTIME_HEADER,
        false,
        Reach::Always,
    ),
    file(
        "nts_runtime_storage.h",
        |_| include_str!("../../../../../runtime/c/nts_runtime_storage.h"),
        false,
        Reach::Always,
    ),
    file(
        super::STRING_VIEW_HEADER_NAME,
        |_| super::STRING_VIEW_HEADER,
        false,
        Reach::Always,
    ),
    file(
        super::RUNTIME_SOURCE_NAME,
        |_| super::RUNTIME_SOURCE,
        true,
        Reach::Always,
    ),
    // nts_runtime.c includes both zmij sources, so they always travel.
    file(
        super::ZMIJ_HEADER_NAME,
        |_| super::ZMIJ_HEADER,
        false,
        Reach::Always,
    ),
    file(
        super::ZMIJ_SOURCE_NAME,
        |_| super::ZMIJ_SOURCE,
        false,
        Reach::Always,
    ),
    file(
        "notices/zmij/LICENSE",
        |_| include_str!("../../../../../runtime/c/zmij/LICENSE"),
        false,
        Reach::Always,
    ),
    // FFC is used under BSL-1.0: machine-executable object code needs no
    // notice. Its unchanged source header carries the full text; all three
    // upstream alternatives stay in compiler attributions.
    file(
        super::FFC_HEADER_NAME,
        |_| super::FFC_HEADER,
        false,
        Reach::Always,
    ),
    // Unicode: one component, under one notice.
    file(
        super::UNICODE_HEADER_NAME,
        |_| super::UNICODE_HEADER,
        false,
        Reach::Unicode,
    ),
    file(
        super::unicode_tables::HEADER_NAME,
        super::unicode_tables::header,
        false,
        Reach::Case,
    ),
    file(
        super::UNICODE_SOURCE_NAME,
        |_| super::UNICODE_SOURCE,
        true,
        Reach::Case,
    ),
    file(
        super::normalize_tables::HEADER_NAME,
        super::normalize_tables::header,
        false,
        Reach::Normalization,
    ),
    file(
        super::NORMALIZE_SOURCE_NAME,
        |_| super::NORMALIZE_SOURCE,
        true,
        Reach::Normalization,
    ),
    file(
        "notices/unicode-data/LICENSE",
        |_| nts_unicode::LICENSE,
        false,
        Reach::UnicodeData,
    ),
];

pub(super) fn support_files(needs: UnicodeNeeds) -> Vec<Support<'static>> {
    CATALOG
        .iter()
        .filter(|file| file.reach.reached(needs))
        .map(|file| Support {
            name: file.name,
            contents: (file.contents)(needs),
            compiled: file.compiled,
        })
        .chain(
            runtime_files::TOPICS
                .iter()
                .map(|&(name, contents)| Support {
                    name,
                    contents,
                    compiled: false,
                }),
        )
        .collect()
}

/// Every catalogued file's name, whatever a program reaches, with no
/// contents rendered.
pub(super) fn every_name() -> impl Iterator<Item = &'static str> {
    CATALOG
        .iter()
        .map(|file| file.name)
        .chain(runtime_files::TOPICS.iter().map(|&(name, _)| name))
}

#[cfg(test)]
thread_local! {
    /// Generated table headers rendered on this thread, by either table
    /// generator's accessor.
    pub(super) static TABLES_RENDERED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use super::{TABLES_RENDERED, UnicodeNeeds};

    fn rendered() -> usize {
        TABLES_RENDERED.with(std::cell::Cell::get)
    }

    #[test]
    fn program_notices_cover_exactly_the_third_party_components() {
        for (unicode, expected) in [
            (super::UnicodeNeeds::NONE, vec!["notices/zmij/LICENSE"]),
            (
                super::UnicodeNeeds::ALL,
                vec!["notices/unicode-data/LICENSE", "notices/zmij/LICENSE"],
            ),
        ] {
            let files = super::support_files(unicode);
            let mut notices: Vec<_> = files
                .iter()
                .filter(|file| file.name.starts_with("notices/"))
                .map(|file| file.name)
                .collect();
            notices.sort_unstable();
            assert_eq!(notices, expected);
            assert!(
                files
                    .iter()
                    .filter(|file| file.name.starts_with("notices/"))
                    .all(|file| !file.compiled && !file.contents.is_empty())
            );
        }
    }

    /// What a program that reaches no Unicode helper is given, and the
    /// names a reused output is cleared of, render no generated table; one
    /// that reaches them all renders them, which shows the count counts.
    #[test]
    fn listing_names_renders_no_table() {
        let before = rendered();
        let names: Vec<_> = crate::emit::every_support_name();
        let plain = super::support_files(UnicodeNeeds::NONE);
        assert_eq!(rendered(), before, "a plain program rendered a table");
        assert!(plain.iter().all(|file| names.contains(&file.name)));

        let all = super::support_files(UnicodeNeeds::ALL);
        assert_eq!(
            rendered(),
            before + 2,
            "both table headers render once each"
        );
        let every: Vec<_> = super::every_name().collect();
        assert_eq!(
            all.iter().map(|file| file.name).collect::<Vec<_>>(),
            every,
            "a program that reaches everything is given every catalogued file"
        );
    }
}
