//! Compile-time plans for ECMAScript `RegExp` literals. The native backends turn
//! continuations into branches. The runner receives the resulting function.

use super::JsText;

pub const GLOBAL: u8 = 1;
pub const STICKY: u8 = 2;
pub(super) const SYNTAX_DIAGNOSTIC: &str = "NTS1010";

const UNIT_END: u32 = 0x1_0000;

/// Half-open, sorted, disjoint ranges. The literal compiler consumes this
/// representation after property resolution and case closure. Neither the
/// matcher nor its emitters depend on how the ranges were obtained.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CharacterSet(Vec<(u32, u32)>);

impl CharacterSet {
    #[must_use]
    pub fn ranges(&self) -> &[(u32, u32)] {
        &self.0
    }

    fn unit(unit: u16) -> Self {
        Self::range(u32::from(unit), u32::from(unit) + 1)
    }

    fn range(start: u32, end: u32) -> Self {
        Self(vec![(start, end)])
    }

    /// Normalize the half-open ranges supplied by character-set resolution.
    #[must_use]
    pub fn from_ranges(mut ranges: Vec<(u32, u32)>) -> Self {
        ranges.sort_unstable();
        let mut out: Vec<(u32, u32)> = Vec::new();
        for (start, end) in ranges {
            match out.last_mut() {
                Some((_, previous_end)) if start <= *previous_end => {
                    *previous_end = (*previous_end).max(end);
                }
                _ => out.push((start, end)),
            }
        }
        Self(out)
    }

    fn union(&self, other: &Self) -> Self {
        Self::from_ranges(self.0.iter().chain(&other.0).copied().collect())
    }

    fn complement(&self) -> Self {
        let mut end = 0;
        let mut ranges = Vec::new();
        for &(start, next) in &self.0 {
            if end < start {
                ranges.push((end, start));
            }
            end = next;
        }
        if end < UNIT_END {
            ranges.push((end, UNIT_END));
        }
        Self(ranges)
    }

    fn width(&self) -> u32 {
        self.0.iter().map(|(start, end)| end - start).sum()
    }
}

/// A continuation in the literal matcher. The indices are compilation data.
/// Only saved continuation addresses are dispatched by the generated code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Accept,
    Consume {
        set: CharacterSet,
        next: usize,
    },
    Assert {
        end: bool,
        next: usize,
    },
    Choice {
        first: usize,
        second: usize,
    },
    BeginRepeat {
        slot: usize,
        next: usize,
    },
    Repeat {
        slot: usize,
        min: u32,
        max: Option<u32>,
        greedy: bool,
        body: usize,
        next: usize,
    },
    AdvanceRepeat {
        slot: usize,
        min: u32,
        next: usize,
    },
}

/// A matcher and its immutable metadata. Literal evaluation itself is an
/// allocation, even when two sites use the same matcher.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Matcher {
    pub source: JsText,
    pub flags: u8,
    pub steps: Vec<Step>,
    pub entry: usize,
    pub repeat_slots: usize,
    pub capture_count: u32,
    pub first: Option<CharacterSet>,
    pub required: Option<CharacterSet>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Syntax(&'static str),
    Unsupported(&'static str),
    Flag(char),
}

#[derive(Debug)]
pub enum Expr {
    Empty,
    Consume(CharacterSet),
    Assert {
        end: bool,
    },
    Sequence(Vec<Self>),
    Alternatives(Vec<Self>),
    Group(Box<Self>),
    Capture {
        index: u32,
        body: Box<Self>,
    },
    Repeat {
        body: Box<Self>,
        min: u32,
        max: Option<u32>,
        greedy: bool,
    },
}

#[derive(Default)]
struct First {
    chars: CharacterSet,
    nullable: bool,
}

impl Expr {
    fn first(&self) -> First {
        match self {
            Self::Consume(set) => First {
                chars: set.clone(),
                nullable: false,
            },
            Self::Empty | Self::Assert { .. } => First {
                nullable: true,
                ..First::default()
            },
            Self::Sequence(terms) => {
                let mut chars = CharacterSet::default();
                for term in terms {
                    let first = term.first();
                    chars = chars.union(&first.chars);
                    if !first.nullable {
                        return First {
                            chars,
                            nullable: false,
                        };
                    }
                }
                First {
                    chars,
                    nullable: true,
                }
            }
            Self::Alternatives(arms) => {
                let mut first = First::default();
                for arm in arms {
                    let other = arm.first();
                    first.chars = first.chars.union(&other.chars);
                    first.nullable |= other.nullable;
                }
                first
            }
            Self::Repeat { body, min, max, .. } => {
                if *max == Some(0) {
                    return First {
                        nullable: true,
                        ..First::default()
                    };
                }
                let mut first = body.first();
                first.nullable |= *min == 0;
                first
            }
            Self::Capture { body, .. } | Self::Group(body) => body.first(),
        }
    }

    /// Every successful path consumes a unit from the returned set. Choosing
    /// the narrowest such set lets a missing suffix reject the whole search
    /// before entering nested repetitions.
    fn required(&self) -> Option<CharacterSet> {
        match self {
            Self::Consume(set) => Some(set.clone()),
            Self::Sequence(terms) => terms
                .iter()
                .filter_map(Self::required)
                .min_by_key(CharacterSet::width),
            Self::Alternatives(terms) => {
                let mut set = CharacterSet::default();
                for term in terms {
                    set = set.union(&term.required()?);
                }
                Some(set)
            }
            Self::Repeat { body, min, .. } if *min > 0 => body.required(),
            Self::Capture { body, .. } | Self::Group(body) => body.required(),
            _ => None,
        }
    }
}

struct Parser<'a> {
    units: &'a [u16],
    at: usize,
    captures: u32,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u16> {
        self.units.get(self.at).copied()
    }

    fn eat(&mut self, byte: u8) -> bool {
        if self.peek() != Some(u16::from(byte)) {
            return false;
        }
        self.at += 1;
        true
    }

    fn next(&mut self) -> Option<u16> {
        let unit = self.peek()?;
        self.at += 1;
        Some(unit)
    }

    fn alternatives(&mut self, depth: usize) -> Result<Expr, Error> {
        let mut arms = vec![self.sequence(depth)?];
        while self.eat(b'|') {
            arms.push(self.sequence(depth)?);
        }
        if arms.len() == 1 {
            Ok(arms.remove(0))
        } else {
            Ok(Expr::Alternatives(arms))
        }
    }

    fn sequence(&mut self, depth: usize) -> Result<Expr, Error> {
        let mut terms = Vec::new();
        while !matches!(self.peek(), None | Some(41 | 124)) {
            let atom = self.atom(depth)?;
            terms.push(self.quantify(atom)?);
        }
        Ok(match terms.len() {
            0 => Expr::Empty,
            1 => terms.remove(0),
            _ => Expr::Sequence(terms),
        })
    }

    fn atom(&mut self, depth: usize) -> Result<Expr, Error> {
        // Annex B permits an incomplete brace sequence as text, but a
        // complete braced quantifier must follow an atom.
        if self.braced_bounds().is_some() {
            return Err(Error::Syntax("nothing to repeat"));
        }
        let unit = self.next().ok_or(Error::Syntax("missing atom"))?;
        match u8::try_from(unit) {
            Ok(b'(') => {
                if depth == 256 {
                    return Err(Error::Unsupported("more than 256 nested groups"));
                }
                let capture = !self.eat(b'?');
                if !capture && !self.eat(b':') {
                    let atom = match self.peek() {
                        Some(33 | 61) => "a lookahead assertion",
                        Some(60) if matches!(self.units.get(self.at + 1), Some(33 | 61)) => {
                            "a lookbehind assertion"
                        }
                        Some(60) => "a named capture group",
                        Some(45 | 105 | 109 | 115) => "a scoped flag group",
                        _ => return Err(Error::Syntax("invalid group")),
                    };
                    return Err(Error::Unsupported(atom));
                }
                let index = self.captures;
                self.captures += u32::from(capture);
                let body = self.alternatives(depth + 1)?;
                if !self.eat(b')') {
                    return Err(Error::Syntax("unterminated group"));
                }
                Ok(if capture {
                    Expr::Capture {
                        index,
                        body: Box::new(body),
                    }
                } else {
                    Expr::Group(Box::new(body))
                })
            }
            Ok(b'^' | b'$') => Ok(Expr::Assert {
                end: unit == u16::from(b'$'),
            }),
            Ok(b'[') => Ok(Expr::Consume(self.class()?)),
            Ok(b'\\') => Ok(Expr::Consume(self.escape(false)?.into_set())),
            Ok(b'.') => Ok(Expr::Consume(
                CharacterSet::from_ranges(vec![(10, 11), (13, 14), (0x2028, 0x202a)]).complement(),
            )),
            Ok(b'*' | b'+' | b'?') => Err(Error::Syntax("nothing to repeat")),
            _ => Ok(Expr::Consume(CharacterSet::unit(unit))),
        }
    }

    fn quantify(&mut self, atom: Expr) -> Result<Expr, Error> {
        let (min, max) = if self.eat(b'*') {
            (0, None)
        } else if self.eat(b'+') {
            (1, None)
        } else if self.eat(b'?') {
            (0, Some(1))
        } else if let Some((min, max)) = self.braced_bounds() {
            if max.is_some_and(|max| max < min) {
                return Err(Error::Syntax("quantifier range is out of order"));
            }
            let bounded =
                |n| u32::try_from(n).map_err(|_| Error::Unsupported("a repeat above 2^32 - 1"));
            (bounded(min)?, max.map(bounded).transpose()?)
        } else {
            return Ok(atom);
        };
        if matches!(atom, Expr::Assert { .. }) {
            return Err(Error::Syntax("assertion cannot be quantified"));
        }
        Ok(Expr::Repeat {
            body: Box::new(atom),
            min,
            max,
            greedy: !self.eat(b'?'),
        })
    }

    fn digits(&mut self) -> Option<u64> {
        let mut number = None::<u64>;
        while let Some(digit @ 48..=57) = self.peek() {
            self.at += 1;
            number = Some(
                number
                    .unwrap_or(0)
                    .saturating_mul(10)
                    .saturating_add(u64::from(digit - 48)),
            );
        }
        number
    }

    fn braced_bounds(&mut self) -> Option<(u64, Option<u64>)> {
        let start = self.at;
        if !self.eat(b'{') {
            return None;
        }
        let Some(min) = self.digits() else {
            self.at = start;
            return None;
        };
        let max = if self.eat(b',') {
            self.digits()
        } else {
            Some(min)
        };
        if !self.eat(b'}') {
            self.at = start;
            return None;
        }
        Some((min, max))
    }

    fn hex(&mut self, len: usize) -> Option<u16> {
        let digits = self.units.get(self.at..self.at + len)?;
        let mut value = 0;
        for &digit in digits {
            let hex = char::from_u32(u32::from(digit))?.to_digit(16)?;
            value = (value << 4) | u16::try_from(hex).ok()?;
        }
        self.at += len;
        Some(value)
    }

    fn escape(&mut self, in_class: bool) -> Result<ClassAtom, Error> {
        let unit = self.next().ok_or(Error::Syntax("trailing backslash"))?;
        let digit = || CharacterSet::range(48, 58);
        let word = || CharacterSet::from_ranges(vec![(48, 58), (65, 91), (95, 96), (97, 123)]);
        // ECMAScript WhiteSpace and LineTerminator, a fixed language set.
        let space = || {
            CharacterSet::from_ranges(vec![
                (9, 14),
                (32, 33),
                (0xa0, 0xa1),
                (0x1680, 0x1681),
                (0x2000, 0x200b),
                (0x2028, 0x202a),
                (0x202f, 0x2030),
                (0x205f, 0x2060),
                (0x3000, 0x3001),
                (0xfeff, 0xff00),
            ])
        };
        let atom = match u8::try_from(unit) {
            Ok(b'd') => ClassAtom::Set(digit()),
            Ok(b'D') => ClassAtom::Set(digit().complement()),
            Ok(b'w') => ClassAtom::Set(word()),
            Ok(b'W') => ClassAtom::Set(word().complement()),
            Ok(b's') => ClassAtom::Set(space()),
            Ok(b'S') => ClassAtom::Set(space().complement()),
            Ok(b'b') if in_class => ClassAtom::Unit(8),
            Ok(b'b' | b'B') if !in_class => {
                return Err(Error::Unsupported("a word-boundary assertion"));
            }
            Ok(b'0') if !matches!(self.peek(), Some(48..=57)) => ClassAtom::Unit(0),
            Ok(b'0'..=b'9' | b'k') => {
                return Err(Error::Unsupported(
                    "a backreference or legacy decimal escape",
                ));
            }
            Ok(b'c') => return Err(Error::Unsupported("a control-letter escape")),
            Ok(b'n') => ClassAtom::Unit(10),
            Ok(b'r') => ClassAtom::Unit(13),
            Ok(b't') => ClassAtom::Unit(9),
            Ok(b'f') => ClassAtom::Unit(12),
            Ok(b'v') => ClassAtom::Unit(11),
            Ok(b'x') => ClassAtom::Unit(self.hex(2).unwrap_or(unit)),
            Ok(b'u') => ClassAtom::Unit(self.hex(4).unwrap_or(unit)),
            _ => ClassAtom::Unit(unit),
        };
        Ok(atom)
    }

    fn class_atom(&mut self) -> Result<ClassAtom, Error> {
        if self.eat(b'\\') {
            self.escape(true)
        } else {
            self.next()
                .map(ClassAtom::Unit)
                .ok_or(Error::Syntax("unterminated character class"))
        }
    }

    fn class(&mut self) -> Result<CharacterSet, Error> {
        let negate = self.eat(b'^');
        let mut ranges = Vec::new();
        while !self.eat(b']') {
            let left = self.class_atom()?;
            if self.peek() == Some(u16::from(b'-'))
                && self.units.get(self.at + 1) != Some(&u16::from(b']'))
            {
                self.at += 1;
                let right = self.class_atom()?;
                let (ClassAtom::Unit(start), ClassAtom::Unit(end)) = (left, right) else {
                    return Err(Error::Unsupported(
                        "a character class escape used as a range endpoint",
                    ));
                };
                if start > end {
                    return Err(Error::Syntax("character-class range is out of order"));
                }
                ranges.push((u32::from(start), u32::from(end) + 1));
            } else {
                ranges.extend(left.into_set().0);
            }
        }
        let set = CharacterSet::from_ranges(ranges);
        Ok(if negate { set.complement() } else { set })
    }
}

enum ClassAtom {
    Unit(u16),
    Set(CharacterSet),
}

impl ClassAtom {
    fn into_set(self) -> CharacterSet {
        match self {
            Self::Unit(unit) => CharacterSet::unit(unit),
            Self::Set(set) => set,
        }
    }
}

struct Graph {
    steps: Vec<Step>,
    repeat_slots: usize,
}

impl Graph {
    fn add(&mut self, step: Step) -> usize {
        let id = self.steps.len();
        self.steps.push(step);
        id
    }

    fn expr(&mut self, expr: &Expr, next: usize) -> usize {
        match expr {
            Expr::Empty => next,
            Expr::Consume(set) => self.add(Step::Consume {
                set: set.clone(),
                next,
            }),
            Expr::Assert { end } => self.add(Step::Assert { end: *end, next }),
            Expr::Sequence(terms) => terms
                .iter()
                .rev()
                .fold(next, |continuation, term| self.expr(term, continuation)),
            Expr::Alternatives(arms) => {
                let mut arms = arms.iter().rev();
                let last = self.expr(arms.next().expect("a disjunction has an arm"), next);
                arms.fold(last, |second, arm| {
                    let first = self.expr(arm, next);
                    self.add(Step::Choice { first, second })
                })
            }
            Expr::Repeat {
                body,
                min,
                max,
                greedy,
            } => self.repeat(body, *min, *max, *greedy, next),
            // test() only observes the chosen span. A capture has the same
            // matching effect as its body until another operation reads it.
            Expr::Capture { body, .. } | Expr::Group(body) => self.expr(body, next),
        }
    }

    fn repeat(
        &mut self,
        body: &Expr,
        min: u32,
        max: Option<u32>,
        greedy: bool,
        next: usize,
    ) -> usize {
        if max == Some(0) {
            return next;
        }
        if min == 1 && max == Some(1) {
            return self.expr(body, next);
        }
        // A single optional iteration and an unbounded loop need no counter.
        // Every other finite maximum uses the repeat slot below.
        if min <= 1 && (max.is_none() || max == Some(1)) && !body.first().nullable {
            let choice = self.add(Step::Accept);
            let body_next = if max == Some(1) { next } else { choice };
            let first = self.expr(body, body_next);
            let (preferred, second) = if greedy { (first, next) } else { (next, first) };
            self.steps[choice] = Step::Choice {
                first: preferred,
                second,
            };
            return if min == 1 { first } else { choice };
        }
        let slot = self.repeat_slots;
        self.repeat_slots += 1;
        let decision = self.add(Step::Accept);
        let advance = self.add(Step::AdvanceRepeat {
            slot,
            min,
            next: decision,
        });
        let body = self.expr(body, advance);
        self.steps[decision] = Step::Repeat {
            slot,
            min,
            max,
            greedy,
            body,
            next,
        };
        self.add(Step::BeginRepeat {
            slot,
            next: decision,
        })
    }
}

/// The frontend performs ECMAScript grammar validation before lowering. This
/// pass builds continuations for the supported atoms.
///
/// # Errors
///
/// Returns a syntax error or the first literal capability the matcher lacks.
pub fn parse_literal(token: &JsText) -> Result<ParsedLiteral, Error> {
    let token = token.utf16();
    let end = token
        .iter()
        .rposition(|&unit| unit == u16::from(b'/'))
        .filter(|&end| end > 0)
        .ok_or(Error::Syntax("unterminated regular expression"))?;
    let mut flags = 0u8;
    let mut unsupported = None;
    for &flag in &token[end + 1..] {
        let flag = char::from_u32(u32::from(flag)).ok_or(Error::Syntax("invalid flag"))?;
        let bit = match flag {
            'g' => GLOBAL,
            'y' => STICKY,
            'd' | 'i' | 'm' | 's' | 'u' | 'v' => {
                unsupported.get_or_insert(flag);
                match flag {
                    'd' => 4,
                    'i' => 8,
                    'm' => 16,
                    's' => 32,
                    'u' => 64,
                    _ => 128,
                }
            }
            _ => return Err(Error::Syntax("invalid flag")),
        };
        if flags & bit != 0 {
            return Err(Error::Syntax("duplicate flag"));
        }
        flags |= bit;
    }
    if flags & 0b1100_0000 == 0b1100_0000 {
        return Err(Error::Syntax("incompatible Unicode flags"));
    }
    if let Some(flag) = unsupported {
        return Err(Error::Flag(flag));
    }
    let pattern = &token[1..end];
    let mut parser = Parser {
        units: pattern,
        at: 0,
        captures: 1,
    };
    let expr = parser.alternatives(0)?;
    if parser.peek().is_some() {
        return Err(Error::Syntax("unmatched closing parenthesis"));
    }
    Ok(ParsedLiteral {
        source: JsText::from_utf16(pattern.to_vec()),
        flags,
        capture_count: parser.captures,
        expr,
    })
}

#[derive(Debug)]
pub struct ParsedLiteral {
    pub source: JsText,
    pub flags: u8,
    pub capture_count: u32,
    pub expr: Expr,
}

/// # Errors
///
/// Returns a syntax error or the first literal capability the matcher lacks.
pub fn literal(token: &JsText) -> Result<Matcher, Error> {
    let ParsedLiteral {
        source,
        flags,
        capture_count,
        expr,
    } = parse_literal(token)?;
    let first = expr.first();
    let first = (!first.nullable).then_some(first.chars);
    let required = expr.required().filter(|set| {
        first
            .as_ref()
            .is_none_or(|first| set.width() < first.width())
    });
    let mut graph = Graph {
        steps: vec![Step::Accept],
        repeat_slots: 0,
    };
    let entry = graph.expr(&expr, 0);
    Ok(Matcher {
        source,
        flags,
        steps: graph.steps,
        entry,
        repeat_slots: graph.repeat_slots,
        capture_count,
        first,
        required,
    })
}
