//! Observe source function symbols from actual C definitions, without pinning
//! the deterministic private disambiguator in every ABI/body assertion.

pub(crate) fn source_symbol<'a>(text: &'a str, source: &str) -> Option<&'a str> {
    let prefix = format!(
        "__nts_fn_{}_",
        nts_codegen_common::symbols::c_private_source(source)
    );
    let source = nts_codegen_common::symbols::c_identifier(source);
    text.lines().filter_map(defined_symbol).find(|symbol| {
        *symbol == source
            || symbol
                .strip_prefix(&prefix)
                .is_some_and(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()))
    })
}

/// The symbol a line defines, where it opens a function definition: at column
/// zero, ending in `{`, its attributes (`cold_regions`) first.
pub(crate) fn defined_symbol(line: &str) -> Option<&str> {
    if line.starts_with(char::is_whitespace) || !line.ends_with('{') {
        return None;
    }
    let line = line
        .strip_prefix("__attribute__((")
        .and_then(|attributes| attributes.split_once(")) "))
        .map_or(line, |(_, rest)| rest);
    let (head, _) = line.split_once('(')?;
    head.rsplit(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .find(|part| !part.is_empty())
}
