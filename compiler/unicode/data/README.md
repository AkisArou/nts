# Vendored Unicode Character Database

One directory per UCD release, named `ucd-<major>.<minor>.<patch>`. The
files are used verbatim as downloaded. They are large; the alternative is a
network fetch at build time. `LICENSE` beside the release directories is
the Unicode License V3 text the data ships under (unicode.org's
`license.txt`); compiler attributions include it through the declared
vendored-data list in `tooling/licenses/licenses.ts`, and emitted programs
carry it as a notice.

| file | what the generator reads |
|---|---|
| `UnicodeData.txt` | simple case mappings (fields 12–14) |
| `SpecialCasing.txt` | unconditional full case mappings, and `Final_Sigma` |
| `DerivedCoreProperties.txt` | `Cased` and `Case_Ignorable` (the `Final_Sigma` context) |
| `UnicodeData.txt`, again | canonical combining classes and decomposition mappings (fields 3 and 5) |
| `CompositionExclusions.txt` | the composites NFC must not recompose (with the singletons and non-starter decompositions it derives) |
| `UnicodeData.txt`, again | General_Category (field 2) and Bidi_Mirrored (field 9), for RegExp property escapes |
| `PropertyAliases.txt`, `PropertyValueAliases.txt` | the names a property escape may spell: binary property aliases, and General_Category and Script value aliases |
| `PropList.txt`, `DerivedCoreProperties.txt`, again | the binary properties ECMA-262 lists that these files define |
| `DerivedNormalizationProps.txt` | `Changes_When_NFKC_Casefolded` |
| `emoji-data.txt` (the UCD's `emoji/emoji-data.txt`) | the emoji binary properties |
| `Scripts.txt`, `ScriptExtensions.txt` | Script and Script_Extensions |
| `emoji-sequences.txt`, `emoji-zwj-sequences.txt` (from `Public/<version>/emoji/`) | the properties of strings `v`-mode escapes name (`RGI_Emoji` and the six it unites) |
| `CaseFolding.txt` | simple case folding (`C` and `S`), RegExp's `Canonicalize` under `u` and `v` |

`NormalizationTest.txt` is read by no generator: the crate's tests run the
normalization reference over every line of it, and the C runtime's probe
compares the emitted tables against the reference over every code point.

## The version is node's (D2)

The directory's version always equals the Unicode version of the node pinned
in `.tool-versions`. `tooling/gate/unicode-version.test.ts` fails when a
compiled program's answers stop matching that node, and
`tooling/gate/unicode-census.test.ts` compares every code point.

## Updating, in the same landing as the node pin

1. Download the files above for the new release from
   `https://www.unicode.org/Public/<version>/ucd/` into a new directory
   `ucd-<version>/` (`emoji-data.txt` from that directory's `emoji/`).
2. Refresh `../LICENSE` from unicode.org's `license.txt`, then
   `sha256sum *.txt ../LICENSE > SHA256SUMS` inside the new directory, and
   check the sums against a second download (or the release's published
   hashes) before trusting them. `build.rs` checks every file the sums
   list, and refuses to read a file they do not list. Update the input's name in
   `tooling/licenses/licenses.ts` and re-run it with `--update`.
3. Update `UCD_DIR` and `UNICODE_VERSION` in the crate
   ([../build.rs](../build.rs), [../src/lib.rs](../src/lib.rs)).
4. Delete the old directory in the same commit: one version per tree, so a
   stale copy can never be generated from by accident.
5. Run the census against the new node. `build.rs` re-checks every
   invariant the fast paths rely on (only U+0130 lengthens a lowercase,
   Latin-1 widening, no plane-crossing single mappings, a free sentinel
   value, and normalization's quick-check floors, pool regions and
   composition shapes); a failure there is the upgrade telling you a fast path changed,
   not a test to relax.
