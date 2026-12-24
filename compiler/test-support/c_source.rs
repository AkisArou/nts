//! The tests' one scan of C source: its tokens, each with the function or macro
//! that owns it. Raw allocator owners and the runtime-helper tables both read
//! the runtime through it, so a definition one test sees the other sees too.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy)]
pub(crate) struct Token<'a> {
    pub(crate) text: &'a str,
    pub(crate) line: usize,
    /// Its byte offset, which tells `#define f(x)` from `#define f (x)`.
    at: usize,
}

impl AsRef<str> for Token<'_> {
    fn as_ref(&self) -> &str {
        self.text
    }
}

/// What a token belongs to: the function whose body holds it, the macro a
/// `#define` on its line names, another directive, or file scope.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(dead_code)] // A harness can use only the scans it needs.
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
                at: begin,
            });
        }
    }
    result
}

/// The function a file-scope `{` opens: the identifier its declarator
/// declares, read back from the parameter list that closes just before the
/// `{`. A declarator in parentheses before that list, as in a function that
/// returns a function pointer (`void (*name(void))(void *)`), holds the name:
/// it is read the same way inside the parentheses.
fn function_before<T: AsRef<str>>(tokens: &[T]) -> Option<&str> {
    let open = group_opening(tokens)?;
    let declarator = &tokens[..open];
    let before = declarator.last()?.as_ref();
    if before == ")" {
        let inner = &declarator[group_opening(declarator)? + 1..declarator.len() - 1];
        return if inner.last()?.as_ref() == ")" {
            function_before(inner)
        } else {
            identifier(inner.last()?.as_ref())
        };
    }
    identifier(before)
}

/// The index of the `(` that the `)` ending `tokens` closes.
fn group_opening<T: AsRef<str>>(tokens: &[T]) -> Option<usize> {
    if tokens.last()?.as_ref() != ")" {
        return None;
    }
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate().rev() {
        if token.as_ref() == ")" {
            depth += 1;
        } else if token.as_ref() == "(" {
            depth -= 1;
            if depth == 0 {
                return Some(index);
            }
        }
    }
    None
}

/// `text` when it is a C identifier, which is all a declarator can name.
fn identifier(text: &str) -> Option<&str> {
    let mut bytes = text.bytes();
    let first = bytes.next()?;
    (!first.is_ascii_digit()
        && (first == b'_' || first.is_ascii_alphabetic())
        && bytes.all(|byte| byte == b'_' || byte.is_ascii_alphanumeric()))
    .then_some(text)
}

/// C splices physical lines before recognizing comments or identifiers.
fn spliced(source: &str) -> String {
    source.replace("\\\r\n", "").replace("\\\n", "")
}

/// Visit every token of `source` with its index and its owner.
#[allow(dead_code)] // A harness can use only the scans it needs.
pub(crate) fn walk(source: &str, mut visit: impl FnMut(&[Token<'_>], usize, Owner<'_>)) {
    let source = spliced(source);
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

/// A function-like macro: its parameters and its replacement list.
struct Macro<'a> {
    parameters: Vec<&'a str>,
    body: Vec<&'a str>,
}

/// The functions `source` defines (with a body, not a declaration) and the
/// function-like macros it `#define`s: every name a caller can call. An
/// object-like macro is not one, though `nts_string_refused` names a value.
///
/// A definition a function-like macro generates counts once the invocation
/// at file scope is expanded, `##` pastes included:
/// `NTS_DATAVIEW_GET1(uint8, uint8_t)` defines `nts_dataview_get_uint8`.
/// Every `#if` branch is read, so a definition for any platform counts.
#[allow(dead_code)] // A harness can use only the scans it needs.
pub(crate) fn definitions(source: &str) -> BTreeSet<String> {
    let source = spliced(source);
    let tokens = tokens(&source);
    let mut macros = BTreeMap::new();
    let mut code = Vec::new();
    let mut found = BTreeSet::new();
    let mut index = 0;
    while index < tokens.len() {
        let line = tokens[index].line;
        let end = tokens[index..]
            .iter()
            .position(|token| token.line != line)
            .map_or(tokens.len(), |length| index + length);
        let first = index
            .checked_sub(1)
            .is_none_or(|before| tokens[before].line != line);
        if !(first && tokens[index].text == "#") {
            code.push(Cow::Borrowed(tokens[index].text));
            index += 1;
            continue;
        }
        let directive = &tokens[index + 1..end];
        if let [define, name, open, rest @ ..] = directive
            && define.text == "define"
            && open.text == "("
            && open.at == name.at + name.text.len()
            && let Some(close) = rest.iter().position(|token| token.text == ")")
        {
            found.insert(name.text.to_owned());
            macros.entry(name.text).or_insert(Macro {
                parameters: rest[..close]
                    .iter()
                    .map(|token| token.text)
                    .filter(|&text| text != ",")
                    .collect(),
                body: rest[close + 1..].iter().map(|token| token.text).collect(),
            });
        }
        index = end;
    }
    let code = expand(&code, &macros, &mut Vec::new());
    let mut depth = 0usize;
    for (index, token) in code.iter().enumerate() {
        if token == "{" {
            if depth == 0
                && let Some(name) = function_before(&code[..index])
            {
                found.insert(name.to_owned());
            }
            depth += 1;
        } else if token == "}" {
            depth = depth.saturating_sub(1);
        }
    }
    found
}

/// `code` with each file-scope invocation of a function-like macro replaced
/// by its expansion, which is expanded in turn. `active` holds the macros
/// being expanded, which C never expands again inside themselves.
fn expand<'a>(
    code: &[Cow<'a, str>],
    macros: &BTreeMap<&'a str, Macro<'a>>,
    active: &mut Vec<&'a str>,
) -> Vec<Cow<'a, str>> {
    let mut result = Vec::with_capacity(code.len());
    let mut depth = 0usize;
    let mut index = 0;
    while index < code.len() {
        let token = &code[index];
        match token.as_ref() {
            "{" => depth += 1,
            "}" => depth = depth.saturating_sub(1),
            _ => {}
        }
        let invoked = (depth == 0 && code.get(index + 1).is_some_and(|next| next == "("))
            .then(|| macros.get_key_value(token.as_ref()))
            .flatten()
            .filter(|(name, _)| !active.contains(name));
        let Some((&name, definition)) = invoked else {
            result.push(code[index].clone());
            index += 1;
            continue;
        };
        let Some((arguments, after)) = arguments(code, index + 1) else {
            result.push(code[index].clone());
            index += 1;
            continue;
        };
        active.push(name);
        result.extend(expand(&substitute(definition, &arguments), macros, active));
        active.pop();
        index = after;
    }
    result
}

/// The arguments of the invocation whose `(` is at `open`, split at its
/// top-level commas, and the index after its `)`.
fn arguments<'c, 'a>(
    code: &'c [Cow<'a, str>],
    open: usize,
) -> Option<(Vec<&'c [Cow<'a, str>]>, usize)> {
    let mut arguments = Vec::new();
    let mut depth = 0usize;
    let mut start = open + 1;
    for (index, token) in code.iter().enumerate().skip(open) {
        match token.as_ref() {
            "(" => depth += 1,
            ")" => {
                depth -= 1;
                if depth == 0 {
                    arguments.push(&code[start..index]);
                    return Some((arguments, index + 1));
                }
            }
            "," if depth == 1 => {
                arguments.push(&code[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    None
}

/// A macro's replacement list with its parameters replaced and `##` pasted.
fn substitute<'a>(definition: &Macro<'a>, arguments: &[&[Cow<'a, str>]]) -> Vec<Cow<'a, str>> {
    let argument = |text: &str| -> Option<Vec<Cow<'a, str>>> {
        if text == "__VA_ARGS__" {
            let start = definition.parameters.iter().position(|&p| p == "...")?;
            let rest = arguments.get(start..)?;
            return Some(rest.join(&Cow::Borrowed(",")));
        }
        let at = definition.parameters.iter().position(|&p| p == text)?;
        Some(
            arguments
                .get(at)
                .map_or_else(Vec::new, |tokens| tokens.to_vec()),
        )
    };
    let mut result: Vec<Cow<'a, str>> = Vec::new();
    let mut paste = false;
    let mut body = definition.body.iter().peekable();
    while let Some(&text) = body.next() {
        // The tokenizer splits punctuation one character at a time.
        if text == "#" && body.peek() == Some(&&"#") {
            body.next();
            paste = true;
            continue;
        }
        let replaced = if text == "#" && body.peek().is_some_and(|next| argument(next).is_some()) {
            body.next();
            vec![Cow::Borrowed("\"\"")]
        } else {
            argument(text).unwrap_or_else(|| vec![Cow::Borrowed(text)])
        };
        let mut replaced = replaced.into_iter();
        if paste && let Some(left) = result.pop() {
            let right = replaced.next().unwrap_or(Cow::Borrowed(""));
            result.push(Cow::Owned(format!("{left}{right}")));
        }
        paste = false;
        result.extend(replaced);
    }
    result
}
