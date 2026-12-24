//! The tests' one scan of C source: its tokens, each with the function or macro
//! that owns it. Raw allocator owners and the runtime-helper tables both read
//! the runtime through it, so a definition one test sees the other sees too.

use std::collections::BTreeSet;

#[derive(Clone, Copy)]
pub(crate) struct Token<'a> {
    pub(crate) text: &'a str,
    pub(crate) line: usize,
}

/// What a token belongs to: the function whose body holds it, the macro a
/// `#define` on its line names, another directive, or file scope.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Owner<'a> {
    File,
    Function(&'a str),
    Macro(&'a str),
    Directive,
}

impl<'a> Owner<'a> {
    /// The owner as a report names it.
    #[allow(dead_code)] // A harness can use only the scans it needs.
    pub(crate) fn name(self) -> &'a str {
        match self {
            Self::File => "<file scope>",
            Self::Function(name) | Self::Macro(name) => name,
            Self::Directive => "<directive>",
        }
    }
}

fn tokens(source: &str) -> Vec<Token<'_>> {
    let mut result = Vec::new();
    let mut line = 1;
    let mut offset = 0;
    let bytes = source.as_bytes();
    while let Some(&byte) = bytes.get(offset) {
        let rest = &bytes[offset..];
        let begin = offset;
        if byte.is_ascii_whitespace() {
            line += usize::from(byte == b'\n');
            offset += 1;
        } else if rest.starts_with(b"//") {
            offset += rest.iter().position(|&b| b == b'\n').unwrap_or(rest.len());
        } else if rest.starts_with(b"/*") {
            let length = rest[2..]
                .windows(2)
                .position(|pair| pair == b"*/")
                .map_or(rest.len(), |at| at + 4);
            line += source[begin..begin + length].matches('\n').count();
            offset += length;
        } else if matches!(byte, b'\'' | b'"') {
            offset += 1;
            while let Some(&part) = bytes.get(offset) {
                offset += 1;
                if part == byte {
                    break;
                }
                if part == b'\\' && offset < bytes.len() {
                    line += usize::from(bytes[offset] == b'\n');
                    offset += 1;
                }
            }
        } else {
            offset += if byte.is_ascii_alphanumeric() || byte == b'_' {
                rest.iter()
                    .take_while(|&&b| b.is_ascii_alphanumeric() || b == b'_')
                    .count()
            } else if rest.starts_with(b"->") {
                2
            } else {
                source[offset..].chars().next().map_or(1, char::len_utf8)
            };
            result.push(Token {
                text: &source[begin..offset],
                line,
            });
        }
    }
    result
}

/// The function a file-scope `{` opens: the name before the parameter list
/// that closes just before it.
fn function_before<'a>(tokens: &[Token<'a>]) -> Option<&'a str> {
    if tokens.last()?.text != ")" {
        return None;
    }
    let mut depth = 0;
    for (index, token) in tokens.iter().enumerate().rev() {
        if token.text == ")" {
            depth += 1;
        } else if token.text == "(" {
            depth -= 1;
            if depth == 0 {
                return Some(tokens.get(index.checked_sub(1)?)?.text);
            }
        }
    }
    None
}

/// Visit every token of `source` with its index and its owner.
pub(crate) fn walk(source: &str, mut visit: impl FnMut(&[Token<'_>], usize, Owner<'_>)) {
    // C splices physical lines before recognizing comments or identifiers.
    let source = source.replace("\\\r\n", "").replace("\\\n", "");
    let tokens = tokens(&source);
    let mut depth = 0usize;
    let mut function = Owner::File;
    let mut directive = None;
    for (index, token) in tokens.iter().enumerate() {
        let first = index
            .checked_sub(1)
            .is_none_or(|before| tokens[before].line != token.line);
        if first {
            directive = (token.text == "#").then(|| {
                tokens
                    .get(index + 1..index + 3)
                    .filter(|parts| parts[0].text == "define")
                    .map_or(Owner::Directive, |parts| Owner::Macro(parts[1].text))
            });
        }
        if directive.is_none() {
            if token.text == "{" {
                if depth == 0 {
                    function =
                        function_before(&tokens[..index]).map_or(Owner::File, Owner::Function);
                }
                depth += 1;
            } else if token.text == "}" {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    function = Owner::File;
                }
            }
        }
        visit(&tokens, index, directive.unwrap_or(function));
    }
}

/// The functions `source` defines (with a body, not a declaration) and the
/// macros it `#define`s.
#[allow(dead_code)] // A harness can use only the scans it needs.
pub(crate) fn definitions(source: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    walk(source, |_, _, owner| {
        if let Owner::Function(name) | Owner::Macro(name) = owner {
            found.insert(name.to_owned());
        }
    });
    found
}
