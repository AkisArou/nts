//! Compile-time plans for ECMAScript `RegExp` literals. The native backends turn
//! continuations into branches. The runner receives the resulting function.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use nts_unicode::{Canonicalization, case_closure};

use super::JsText;

pub const GLOBAL: u8 = 1;
pub const STICKY: u8 = 2;
const IGNORE_CASE: u8 = 8;
/// `u`: the pattern and the subject are read as code points.
pub const UNICODE: u8 = 64;
/// `v`: `u`'s code points, with class set operations and strings in classes.
pub const UNICODE_SETS: u8 = 128;
pub(super) const SYNTAX_DIAGNOSTIC: &str = "NTS1010";

/// One past the last UTF-16 code unit: the domain of a pattern without `u`.
pub const UNIT_END: u32 = 0x1_0000;
/// One past the last code point: the domain of a pattern with `u`.
pub const POINT_END: u32 = 0x11_0000;

const LEAD: u32 = 0xD800;
const TRAIL: u32 = 0xDC00;

const fn is_lead(unit: u16) -> bool {
    unit & 0xFC00 == 0xD800
}

const fn is_trail(unit: u16) -> bool {
    unit & 0xFC00 == 0xDC00
}

const fn pair(lead: u16, trail: u16) -> u32 {
    0x1_0000 + ((lead as u32 - LEAD) << 10) + (trail as u32 - TRAIL)
}

/// Half-open, sorted, disjoint ranges of characters: code units without `u`,
/// code points with it. The literal compiler consumes this representation
/// after property resolution and case closure. Neither the matcher nor its
/// emitters depend on how the ranges were obtained.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CharacterSet(Vec<(u32, u32)>);

impl CharacterSet {
    #[must_use]
    pub fn ranges(&self) -> &[(u32, u32)] {
        &self.0
    }

    fn point(point: u32) -> Self {
        Self::range(point, point + 1)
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

    fn contains(&self, point: u32) -> bool {
        let at = self.0.partition_point(|&(_, end)| end <= point);
        self.0.get(at).is_some_and(|&(start, _)| start <= point)
    }

    fn intersection(&self, other: &Self) -> Self {
        let (mut left, mut right) = (0, 0);
        let mut ranges = Vec::new();
        while let (Some(&(a, b)), Some(&(c, d))) = (self.0.get(left), other.0.get(right)) {
            let (start, end) = (a.max(c), b.min(d));
            if start < end {
                ranges.push((start, end));
            }
            if b < d {
                left += 1;
            } else {
                right += 1;
            }
        }
        Self(ranges)
    }

    /// The members of this set outside `other`.
    #[must_use]
    pub fn difference(&self, other: &Self) -> Self {
        self.intersection(&other.complement(POINT_END))
    }

    /// The characters of `0..domain` outside this set.
    fn complement(&self, domain: u32) -> Self {
        let mut end = 0;
        let mut ranges = Vec::new();
        for &(start, next) in &self.0 {
            if end < start {
                ranges.push((end, start));
            }
            end = next;
        }
        if end < domain {
            ranges.push((end, domain));
        }
        Self(ranges)
    }

    /// The code units that can begin one of this set's characters in UTF-16:
    /// each member below 0x10000 itself, and the lead surrogate of each
    /// supplementary member. A search for the image never skips a position
    /// where a member starts.
    #[must_use]
    pub fn unit_image(&self) -> Self {
        let lead = |point: u32| LEAD + ((point - UNIT_END) >> 10);
        let mut ranges = Vec::with_capacity(self.0.len());
        for &(start, end) in &self.0 {
            if start < UNIT_END {
                ranges.push((start, end.min(UNIT_END)));
            }
            if end > UNIT_END {
                ranges.push((lead(start.max(UNIT_END)), lead(end - 1) + 1));
            }
        }
        Self::from_ranges(ranges)
    }

    /// One past the largest member, or 0 for the empty set.
    #[must_use]
    pub fn end(&self) -> u32 {
        self.0.last().map_or(0, |&(_, end)| end)
    }

    #[must_use]
    pub fn width(&self) -> u32 {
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
    Capture {
        slot: usize,
        start: bool,
        next: usize,
    },
    ClearCaptures {
        slots: Range<usize>,
        next: usize,
    },
    Backreference {
        slot: usize,
        next: usize,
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

impl Step {
    /// Whether this step can reject the path that reached it, sending the
    /// search back to its last saved choice. A matcher none of whose
    /// reachable steps can fail accepts on its first path and never
    /// backtracks.
    #[must_use]
    pub const fn can_fail(&self) -> bool {
        match self {
            Self::Consume { .. }
            | Self::Assert { .. }
            | Self::Backreference { .. }
            | Self::AdvanceRepeat { .. } => true,
            Self::Accept
            | Self::Choice { .. }
            | Self::Capture { .. }
            | Self::ClearCaptures { .. }
            | Self::BeginRepeat { .. }
            | Self::Repeat { .. } => false,
        }
    }

    /// The continuations this step goes on to directly. A consume from the
    /// empty set never goes on: it can only fail.
    pub fn successors(&self) -> impl Iterator<Item = usize> {
        let (first, second) = match *self {
            Self::Accept => (None, None),
            Self::Consume { ref set, next } => ((!set.ranges().is_empty()).then_some(next), None),
            Self::Assert { next, .. }
            | Self::Capture { next, .. }
            | Self::ClearCaptures { next, .. }
            | Self::Backreference { next, .. }
            | Self::BeginRepeat { next, .. }
            | Self::AdvanceRepeat { next, .. } => (Some(next), None),
            Self::Choice { first, .. } => (Some(first), None),
            Self::Repeat { body, next, .. } => (Some(body), Some(next)),
        };
        first.into_iter().chain(second)
    }

    /// The continuation this step saves for a later failure to resume.
    #[must_use]
    pub const fn resume(&self) -> Option<usize> {
        match *self {
            Self::Choice { second, .. } => Some(second),
            Self::Repeat {
                greedy, body, next, ..
            } => Some(if greedy { next } else { body }),
            Self::Accept
            | Self::Consume { .. }
            | Self::Assert { .. }
            | Self::Capture { .. }
            | Self::ClearCaptures { .. }
            | Self::Backreference { .. }
            | Self::BeginRepeat { .. }
            | Self::AdvanceRepeat { .. } => None,
        }
    }
}

/// Continuations reachable from the matcher entry, including choices resumed
/// by failure. Saved continuations join the walk only once a reachable step
/// can fail.
#[derive(Debug)]
pub struct Reach {
    pub steps: BTreeSet<usize>,
    pub resumes: BTreeSet<usize>,
    pub fails: bool,
}

#[must_use]
pub fn reach(steps: &[Step], entry: usize) -> Reach {
    let mut reached = BTreeSet::new();
    let mut resumes = BTreeSet::new();
    let mut fails = false;
    let mut pending = vec![entry];
    while let Some(index) = pending.pop() {
        if !reached.insert(index) {
            continue;
        }
        let step = &steps[index];
        pending.extend(step.successors());
        if let Some(target) = step.resume()
            && resumes.insert(target)
            && fails
        {
            pending.push(target);
        }
        if !fails && step.can_fail() {
            fails = true;
            pending.extend(resumes.iter().copied());
        }
    }
    if !fails {
        resumes.clear();
    }
    Reach {
        steps: reached,
        resumes,
        fails,
    }
}

/// A matcher and its immutable metadata. Literal evaluation itself is an
/// allocation, even when two sites use the same matcher.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Matcher {
    pub source: JsText,
    pub flags: u8,
    pub steps: Vec<Step>,
    pub entry: usize,
    /// Undoable slots for observed captures and counted repetitions.
    pub state_slots: usize,
    pub capture_count: u32,
    /// Code units a match can begin with, when no match is empty.
    pub first: Option<CharacterSet>,
    /// Code units every match contains one of.
    pub required: Option<CharacterSet>,
    /// Whether a retained step consumes a set derived from the Unicode
    /// Character Database through a property escape or case closure. The
    /// program then carries the data's license notice.
    pub unicode_data: bool,
}

impl Matcher {
    /// The literal as `RegExp.prototype.toString` renders it. The source
    /// already has the escapes of a literal; flags use specification order.
    #[must_use]
    pub fn display_text(&self) -> JsText {
        let mut units = vec![u16::from(b'/')];
        units.extend(self.source.encode_utf16());
        units.push(u16::from(b'/'));
        for (letter, flag) in [
            (b'g', GLOBAL),
            (b'i', IGNORE_CASE),
            (b'u', UNICODE),
            (b'v', UNICODE_SETS),
            (b'y', STICKY),
        ] {
            if self.flags & flag != 0 {
                units.push(u16::from(letter));
            }
        }
        JsText::from_utf16(units)
    }

    /// Whether the subject is read as code points (`u` or `v`).
    #[must_use]
    pub const fn unicode(&self) -> bool {
        self.flags & (UNICODE | UNICODE_SETS) != 0
    }

    /// The rule for a case-insensitive backreference in this matcher.
    #[must_use]
    pub const fn backreference_folding(&self) -> Option<Canonicalization> {
        folding(self.flags)
    }

    /// Whether consuming from `set` must read a surrogate pair as one code
    /// point. Only a set reaching the surrogates can tell a pair from its
    /// lead: below 0xD800 both a pair and a lone surrogate are rejected.
    #[must_use]
    pub fn decodes(&self, set: &CharacterSet) -> bool {
        self.unicode() && set.end() > LEAD
    }

    /// Whether no subject can match: every match holds a unit of each
    /// prefilter, so an empty one (`/[]/`, `/\P{Any}/u`) rules out all of
    /// them, and the search returns without reading the subject.
    #[must_use]
    pub fn matches_nothing(&self) -> bool {
        [&self.first, &self.required]
            .into_iter()
            .flatten()
            .any(|set| set.ranges().is_empty())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Syntax(&'static str),
    Unsupported(&'static str),
    Flag(char),
}

const fn folding(flags: u8) -> Option<Canonicalization> {
    if flags & IGNORE_CASE == 0 {
        None
    } else if flags & (UNICODE | UNICODE_SETS) == 0 {
        Some(Canonicalization::Legacy)
    } else {
        Some(Canonicalization::SimpleFolding)
    }
}

#[derive(Debug)]
pub enum Expr {
    Empty,
    Consume {
        set: CharacterSet,
        /// Whether the atom used a property escape or added case-folded characters.
        unicode_data: bool,
    },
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
    Backreference {
        captures: Vec<u32>,
        /// Source offset used to identify forward references and self references.
        at: usize,
    },
    Repeat {
        captures: Range<u32>,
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
            Self::Consume { set, .. } => First {
                chars: set.clone(),
                nullable: false,
            },
            Self::Empty | Self::Assert { .. } | Self::Backreference { .. } => First {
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
            Self::Consume { set, .. } => Some(set.clone()),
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

#[derive(Default, Debug)]
struct CaptureInventory {
    /// The closing parenthesis of each numbered capture, from index 1.
    ends: Vec<usize>,
    names: BTreeMap<String, Vec<NamedCapture>>,
}

#[derive(Debug)]
struct NamedCapture {
    index: u32,
    /// The disjunctions containing the group, with the offset of each arm.
    arms: Vec<(usize, usize)>,
}

impl CaptureInventory {
    fn before(&self, index: u32, at: usize) -> bool {
        self.ends[index as usize - 1] < at
    }

    fn name(&mut self, name: String, arms: &[(usize, usize)]) -> Result<(), Error> {
        let captures = self.names.entry(name).or_default();
        if captures.iter().any(|capture| {
            !capture
                .arms
                .iter()
                .zip(arms)
                .take_while(|(a, b)| a.0 == b.0)
                .any(|(a, b)| a.1 != b.1)
        }) {
            return Err(Error::Syntax("duplicate named capture"));
        }
        captures.push(NamedCapture {
            index: u32::try_from(self.ends.len()).expect("a capture index fits in u32"),
            arms: arms.to_vec(),
        });
        Ok(())
    }
}

struct Parser<'a> {
    units: &'a [u16],
    at: usize,
    captures: u32,
    inventory: Option<CaptureInventory>,
    unicode: bool,
    canonicalization: Option<Canonicalization>,
    /// An atom whose parsing raises this count consumes UCD-derived data.
    unicode_sets: usize,
    /// `v`: classes are class set expressions, which may hold strings.
    sets: bool,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u16> {
        self.units.get(self.at).copied()
    }

    /// Every character a pattern can name: code units, or code points under `u`.
    const fn domain(&self) -> u32 {
        if self.unicode { POINT_END } else { UNIT_END }
    }

    /// `unit`, already read, as a pattern character: under `u` a surrogate
    /// pair in the source is one code point.
    fn point(&mut self, unit: u16) -> u32 {
        if self.unicode {
            self.code_point(unit)
        } else {
            u32::from(unit)
        }
    }

    fn code_point(&mut self, unit: u16) -> u32 {
        if is_lead(unit)
            && let Some(trail) = self.peek().filter(|&trail| is_trail(trail))
        {
            self.at += 1;
            return pair(unit, trail);
        }
        u32::from(unit)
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
            let first_capture = self.captures;
            let atom = self.atom(depth)?;
            terms.push(self.quantify(atom, first_capture)?);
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
            Ok(b'(') => self.group(depth),
            Ok(b'^' | b'$') => Ok(Expr::Assert {
                end: unit == u16::from(b'$'),
            }),
            Ok(b'[') if self.sets => {
                let read = self.unicode_sets;
                let (set, _) = self.class_contents()?;
                Ok(self.class_set(set, read))
            }
            Ok(b'[') => {
                let read = self.unicode_sets;
                let set = self.class()?;
                Ok(self.consume(set, read))
            }
            Ok(b'\\') if let Some(reference) = self.backreference()? => Ok(reference),
            Ok(b'\\') if self.sets => {
                let read = self.unicode_sets;
                Ok(match self.set_escape(false)? {
                    Operand::Char(point) => {
                        let set = self.close_case(CharacterSet::point(point));
                        self.consume(set, read)
                    }
                    Operand::Set(set, _) => self.class_set(set, read),
                })
            }
            Ok(b'\\') => {
                let read = self.unicode_sets;
                let set = match self.escape(false)? {
                    ClassAtom::Point(point) => self.close_case(CharacterSet::point(point)),
                    ClassAtom::Set(set) => self.close_case(set),
                    ClassAtom::ClosedSet(set) => set,
                };
                Ok(self.consume(set, read))
            }
            Ok(b'.') => Ok(Expr::Consume {
                set: CharacterSet::from_ranges(vec![(10, 11), (13, 14), (0x2028, 0x202a)])
                    .complement(self.domain()),
                unicode_data: false,
            }),
            Ok(b'*' | b'+' | b'?') => Err(Error::Syntax("nothing to repeat")),
            // Annex B reads these as text only without `u`.
            Ok(b'{' | b'}' | b']') if self.unicode => Err(Error::Syntax("lone quantifier bracket")),
            _ => {
                let read = self.unicode_sets;
                let point = self.point(unit);
                let set = self.close_case(CharacterSet::point(point));
                Ok(self.consume(set, read))
            }
        }
    }

    fn group(&mut self, depth: usize) -> Result<Expr, Error> {
        if depth == 256 {
            return Err(Error::Unsupported("more than 256 nested groups"));
        }
        let capture = if self.named_capture() {
            self.capture_inventory()?;
            self.at += 2;
            self.group_name()?;
            true
        } else if !self.eat(b'?') {
            true
        } else if self.eat(b':') {
            false
        } else {
            let atom = match self.peek() {
                Some(33 | 61) => "a lookahead assertion",
                Some(60) => "a lookbehind assertion",
                Some(45 | 105 | 109 | 115) => "a scoped flag group",
                _ => return Err(Error::Syntax("invalid group")),
            };
            return Err(Error::Unsupported(atom));
        };
        let index = self.captures;
        self.captures += u32::from(capture);
        let body = Box::new(self.alternatives(depth + 1)?);
        if !self.eat(b')') {
            return Err(Error::Syntax("unterminated group"));
        }
        Ok(if capture {
            Expr::Capture { index, body }
        } else {
            Expr::Group(body)
        })
    }

    /// A named group prefix, with the opening parenthesis already read.
    fn named_capture(&self) -> bool {
        matches!(&self.units[self.at..], [63, 60, ..])
            && !matches!(self.units.get(self.at + 2), Some(33 | 61))
    }

    fn group_name(&mut self) -> Result<String, Error> {
        const INVALID: Error = Error::Syntax("invalid capture group name");
        let mut name = String::new();
        while !self.eat(b'>') {
            let unit = self.next().ok_or(INVALID)?;
            // Group names use Unicode identifier grammar even without u or v.
            let point = if unit == u16::from(b'\\') {
                if !self.eat(b'u') {
                    return Err(INVALID);
                }
                self.unicode_escape()?
            } else {
                self.code_point(unit)
            };
            let property = if name.is_empty() {
                "ID_Start"
            } else {
                "ID_Continue"
            };
            let ranges = nts_unicode::property_escape(property, None)
                .expect("an ECMAScript identifier property");
            let index = ranges.partition_point(|&(_, end)| end < point);
            let extra =
                matches!(point, 36 | 95) || (!name.is_empty() && matches!(point, 0x200C | 0x200D));
            if !extra && ranges.get(index).is_none_or(|&(start, _)| start > point) {
                return Err(INVALID);
            }
            name.push(char::from_u32(point).ok_or(INVALID)?);
        }
        if name.is_empty() {
            Err(INVALID)
        } else {
            Ok(name)
        }
    }

    /// Decimal escapes use the number of captures in the entire pattern.
    /// The inventory also resolves names, and records when a forward matcher
    /// can first see a completed capture. Build it on the first such escape.
    fn capture_inventory(&mut self) -> Result<&CaptureInventory, Error> {
        if self.inventory.is_none() {
            let resume = std::mem::replace(&mut self.at, 0);
            let captures = self.scan_captures();
            self.at = resume;
            self.inventory = Some(captures?);
        }
        Ok(self.inventory.as_ref().expect("the capture inventory"))
    }

    fn scan_captures(&mut self) -> Result<CaptureInventory, Error> {
        let mut captures = CaptureInventory::default();
        let mut groups = Vec::new();
        let mut arms = vec![(0, 0)];
        let mut classes = 0usize;
        while let Some(unit) = self.next() {
            match unit {
                92 => {
                    self.next();
                }
                91 if classes == 0 || self.sets => classes += 1,
                93 if classes != 0 => classes -= 1,
                _ if classes != 0 => {}
                40 => {
                    let group = self.at;
                    let named = self.named_capture();
                    let index = if named || self.peek() != Some(63) {
                        let index = captures.ends.len();
                        captures.ends.push(usize::MAX);
                        if named {
                            self.at += 2;
                            captures.name(self.group_name()?, &arms)?;
                        }
                        Some(index)
                    } else {
                        None
                    };
                    groups.push(index);
                    arms.push((group, group));
                }
                41 => {
                    if let Some(group) = groups.pop() {
                        arms.pop();
                        if let Some(index) = group {
                            captures.ends[index] = self.at;
                        }
                    }
                }
                124 => arms.last_mut().expect("the root disjunction").1 = self.at,
                _ => {}
            }
        }
        Ok(captures)
    }

    fn backreference(&mut self) -> Result<Option<Expr>, Error> {
        let at = self.at;
        let captures = match self.peek() {
            Some(49..=57) => {
                let number = self.digits().expect("a decimal digit");
                if number > self.capture_inventory()?.ends.len() as u64 {
                    if self.unicode {
                        return Err(Error::Syntax("invalid backreference index"));
                    }
                    // Let the escape parser diagnose the Annex B escape.
                    self.at = at;
                    return Ok(None);
                }
                vec![u32::try_from(number).expect("a capture index fits in u32")]
            }
            Some(107) if self.unicode || !self.capture_inventory()?.names.is_empty() => {
                self.at += 1;
                if !self.eat(b'<') {
                    return Err(Error::Syntax("missing named backreference"));
                }
                let name = self.group_name()?;
                self.capture_inventory()?
                    .names
                    .get(&name)
                    .ok_or(Error::Syntax("unknown named backreference"))?
                    .iter()
                    .map(|capture| capture.index)
                    .collect()
            }
            _ => return Ok(None),
        };
        Ok(Some(Expr::Backreference { captures, at }))
    }

    /// An atom's set, with the provenance gathered while parsing it.
    const fn consume(&self, set: CharacterSet, read: usize) -> Expr {
        Expr::Consume {
            set,
            unicode_data: self.unicode_sets > read,
        }
    }

    fn close_case(&mut self, set: CharacterSet) -> CharacterSet {
        if let Some(rule) = self.canonicalization
            && let Some(ranges) = case_closure(rule, set.ranges())
        {
            self.unicode_sets += 1;
            CharacterSet(ranges)
        } else {
            set
        }
    }

    fn quantify(&mut self, atom: Expr, first_capture: u32) -> Result<Expr, Error> {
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
            captures: first_capture..self.captures,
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

    /// The rest of `\u` under `u`: `{X...}` up to U+10FFFF, or four hex
    /// digits, where an escaped lead and an escaped trail make one point.
    fn unicode_escape(&mut self) -> Result<u32, Error> {
        if self.eat(b'{') {
            let mut value = 0u32;
            let mut digits = 0;
            while let Some(hex) = self
                .peek()
                .and_then(|unit| char::from_u32(u32::from(unit)))
                .and_then(|unit| unit.to_digit(16))
            {
                self.at += 1;
                digits += 1;
                value = (value << 4 | hex).min(POINT_END);
            }
            if digits == 0 || value >= POINT_END || !self.eat(b'}') {
                return Err(Error::Syntax("invalid Unicode escape"));
            }
            return Ok(value);
        }
        let lead = self.hex(4).ok_or(Error::Syntax("invalid Unicode escape"))?;
        // An escaped trail joins the lead into one code point; anything
        // else after it, another escape included, is read on its own.
        let resume = self.at;
        if is_lead(lead)
            && self.eat(b'\\')
            && self.eat(b'u')
            && let Some(trail) = self.hex(4).filter(|&trail| is_trail(trail))
        {
            return Ok(pair(lead, trail));
        }
        self.at = resume;
        Ok(u32::from(lead))
    }

    /// The rest of `\p{...}` or `\P{...}` under `u`: a property, exactly as
    /// ECMA-262 spells it, generated from the pinned UCD.
    fn property(&mut self, negate: bool) -> Result<CharacterSet, Error> {
        let (name, value) = self.property_name()?;
        let ranges =
            nts_unicode::property_escape(&name, value.as_deref()).ok_or(INVALID_PROPERTY)?;
        self.unicode_sets += 1;
        let set = CharacterSet::from_ranges(ranges.iter().map(|&(lo, hi)| (lo, hi + 1)).collect());
        // Under `u`, \P takes the complement before case closure.
        Ok(if negate {
            set.complement(POINT_END)
        } else {
            set
        })
    }

    /// The braced rest of `\\p{...}`: a name, and a value after `=`.
    fn property_name(&mut self) -> Result<(String, Option<String>), Error> {
        if !self.eat(b'{') {
            return Err(INVALID_PROPERTY);
        }
        let name = self.property_word();
        let value = self.eat(b'=').then(|| self.property_word());
        if !self.eat(b'}') {
            return Err(INVALID_PROPERTY);
        }
        Ok((name, value))
    }

    /// A property name or value: ASCII letters, digits and `_`.
    fn property_word(&mut self) -> String {
        let start = self.at;
        while let Some(unit) = self.peek().and_then(|unit| u8::try_from(unit).ok())
            && (unit == b'_' || unit.is_ascii_alphanumeric())
        {
            self.at += 1;
        }
        self.units[start..self.at]
            .iter()
            .map(|&unit| char::from(u8::try_from(unit).expect("an ASCII unit")))
            .collect()
    }

    fn escape(&mut self, in_class: bool) -> Result<ClassAtom, Error> {
        let unit = self.next().ok_or(Error::Syntax("trailing backslash"))?;
        let domain = self.domain();
        let digit = || CharacterSet::range(48, 58);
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
            Ok(b'd') => ClassAtom::ClosedSet(digit()),
            Ok(b'D') => ClassAtom::ClosedSet(digit().complement(domain)),
            Ok(b'w' | b'W') => {
                // WordCharacters includes ASCII word characters' case
                // equivalents, then \W complements that set.
                let word = self.close_case(CharacterSet::from_ranges(vec![
                    (48, 58),
                    (65, 91),
                    (95, 96),
                    (97, 123),
                ]));
                ClassAtom::ClosedSet(if unit == u16::from(b'W') {
                    word.complement(domain)
                } else {
                    word
                })
            }
            Ok(b's') => ClassAtom::ClosedSet(space()),
            Ok(b'S') => ClassAtom::ClosedSet(space().complement(domain)),
            Ok(b'p' | b'P') if self.unicode => {
                ClassAtom::Set(self.property(unit == u16::from(b'P'))?)
            }
            Ok(b'b') if in_class => ClassAtom::Point(8),
            Ok(b'b' | b'B') if !in_class => {
                return Err(Error::Unsupported("a word-boundary assertion"));
            }
            Ok(b'0') if !matches!(self.peek(), Some(48..=57)) => ClassAtom::Point(0),
            Ok(b'0'..=b'9') if !self.unicode => {
                return Err(Error::Unsupported("a legacy decimal escape"));
            }
            Ok(b'k') if self.unicode || !self.capture_inventory()?.names.is_empty() => {
                return Err(Error::Syntax("invalid named backreference escape"));
            }
            Ok(b'c') => return Err(Error::Unsupported("a control-letter escape")),
            Ok(b'n') => ClassAtom::Point(10),
            Ok(b'r') => ClassAtom::Point(13),
            Ok(b't') => ClassAtom::Point(9),
            Ok(b'f') => ClassAtom::Point(12),
            Ok(b'v') => ClassAtom::Point(11),
            Ok(b'u') if self.unicode => ClassAtom::Point(self.unicode_escape()?),
            Ok(b'x') if self.unicode => ClassAtom::Point(u32::from(
                self.hex(2)
                    .ok_or(Error::Syntax("invalid hexadecimal escape"))?,
            )),
            Ok(b'x') => ClassAtom::Point(u32::from(self.hex(2).unwrap_or(unit))),
            Ok(b'u') => ClassAtom::Point(u32::from(self.hex(4).unwrap_or(unit))),
            // Under `u` only a syntax character, `/`, and `-` in a class
            // escape themselves.
            Ok(
                b'^' | b'$' | b'\\' | b'.' | b'*' | b'+' | b'?' | b'(' | b')' | b'[' | b']' | b'{'
                | b'}' | b'|' | b'/',
            ) => ClassAtom::Point(u32::from(unit)),
            Ok(b'-') if in_class => ClassAtom::Point(u32::from(unit)),
            _ if self.unicode => return Err(Error::Syntax("invalid escape")),
            _ => ClassAtom::Point(self.point(unit)),
        };
        Ok(atom)
    }

    /// `MaybeSimpleCaseFolding`: under `v` and `i`, class set operations
    /// work on the characters' simple case foldings, and the class is
    /// closed over case only once it is complete ([`Self::class_set`]).
    fn fold(&mut self, set: CharacterSet) -> CharacterSet {
        if self.canonicalization.is_none() {
            return set;
        }
        let folded = CharacterSet(nts_unicode::simple_fold(set.ranges()));
        if folded != set {
            self.unicode_sets += 1;
        }
        folded
    }

    fn fold_string(&self, string: Vec<u32>) -> Vec<u32> {
        match self.canonicalization {
            Some(rule) => string
                .into_iter()
                .map(|point| nts_unicode::canonicalize(rule, point))
                .collect(),
            None => string,
        }
    }

    /// `CharacterComplement`: the characters outside `set` among
    /// `AllCharacters`, which under `v` and `i` are only those simple case
    /// folding leaves unchanged.
    fn set_complement(&mut self, set: &CharacterSet) -> CharacterSet {
        if self.canonicalization.is_none() {
            return set.complement(POINT_END);
        }
        self.unicode_sets += 1;
        CharacterSet(nts_unicode::simple_fold_fixed_points()).difference(set)
    }

    /// A `v` class after its `[`, through its `]`: the characters and
    /// strings it names, and whether it may contain strings, which is a
    /// property of its syntax rather than of its value.
    fn class_contents(&mut self) -> Result<(ClassSet, bool), Error> {
        let negate = self.eat(b'^');
        let (set, strings) = if self.eat(b']') {
            (ClassSet::default(), false)
        } else {
            self.class_expression()?
        };
        if !negate {
            return Ok((set, strings));
        }
        if strings {
            return Err(Error::Syntax(
                "a negated character class that may contain strings",
            ));
        }
        let chars = self.set_complement(&set.chars);
        Ok((
            ClassSet {
                chars,
                strings: BTreeSet::new(),
            },
            false,
        ))
    }

    fn ahead(&self, operator: u8) -> bool {
        self.peek() == Some(u16::from(operator))
            && self.units.get(self.at + 1) == Some(&u16::from(operator))
    }

    /// A non-empty `ClassSetExpression` and its `]`: a union, or a chain of
    /// one operator, `&&` or `--`, between operands. Mixing operators, or a
    /// range or a union as an operand of one, needs a nested class.
    fn class_expression(&mut self) -> Result<(ClassSet, bool), Error> {
        const MIXED: Error = Error::Syntax("class set operators mixed without a nested class");
        let (first, strings, range) = self.class_union_item()?;
        let operator = if self.ahead(b'&') {
            Some(b'&')
        } else if self.ahead(b'-') {
            Some(b'-')
        } else {
            None
        };
        if let Some(operator) = operator {
            if range {
                return Err(MIXED);
            }
            let (mut set, mut strings) = (first, strings);
            while !self.eat(b']') {
                if !self.ahead(operator) {
                    return Err(if self.peek().is_none() {
                        Error::Syntax("unterminated character class")
                    } else {
                        MIXED
                    });
                }
                self.at += 2;
                if operator == b'&' && self.peek() == Some(u16::from(b'&')) {
                    return Err(Error::Syntax("a reserved double punctuator in a class"));
                }
                let (operand, operand_strings) = match self.class_operand()? {
                    Operand::Char(point) => (self.single(point), false),
                    Operand::Set(set, strings) => (set, strings),
                };
                if operator == b'&' {
                    set = set.intersection(&operand);
                    strings &= operand_strings;
                } else {
                    set = set.difference(&operand);
                }
            }
            return Ok((set, strings));
        }
        let (mut set, mut strings) = (first, strings);
        while !self.eat(b']') {
            if self.peek().is_none() {
                return Err(Error::Syntax("unterminated character class"));
            }
            if self.ahead(b'&') || self.ahead(b'-') {
                return Err(MIXED);
            }
            let (item, item_strings, _) = self.class_union_item()?;
            set = set.union(item);
            strings |= item_strings;
        }
        Ok((set, strings))
    }

    fn single(&mut self, point: u32) -> ClassSet {
        ClassSet {
            chars: self.fold(CharacterSet::point(point)),
            strings: BTreeSet::new(),
        }
    }

    /// An operand of a union, which may also be a range: the set, whether
    /// it may contain strings, and whether it was a range.
    fn class_union_item(&mut self) -> Result<(ClassSet, bool, bool), Error> {
        match self.class_operand()? {
            Operand::Set(set, strings) => Ok((set, strings, false)),
            Operand::Char(start) if self.peek() == Some(u16::from(b'-')) && !self.ahead(b'-') => {
                self.at += 1;
                let Operand::Char(end) = self.class_operand()? else {
                    return Err(Error::Syntax(
                        "a character class escape used as a range endpoint",
                    ));
                };
                if start > end {
                    return Err(Error::Syntax("character-class range is out of order"));
                }
                let chars = self.fold(CharacterSet::range(start, end + 1));
                Ok((
                    ClassSet {
                        chars,
                        strings: BTreeSet::new(),
                    },
                    false,
                    true,
                ))
            }
            Operand::Char(point) => Ok((self.single(point), false, false)),
        }
    }

    /// A `ClassSetOperand`: a nested class, a class escape, `\q{...}`, or a
    /// single character.
    fn class_operand(&mut self) -> Result<Operand, Error> {
        let unit = self
            .next()
            .ok_or(Error::Syntax("unterminated character class"))?;
        match u8::try_from(unit) {
            Ok(b'[') => {
                let (set, strings) = self.class_contents()?;
                Ok(Operand::Set(set, strings))
            }
            Ok(b'\\') => self.set_escape(true),
            _ => Ok(Operand::Char(self.set_character(unit)?)),
        }
    }

    /// An unescaped `ClassSetCharacter`, already read: anything but the
    /// class set syntax characters and the first of a reserved double
    /// punctuator.
    fn set_character(&mut self, unit: u16) -> Result<u32, Error> {
        match u8::try_from(unit) {
            Ok(b'(' | b')' | b'[' | b']' | b'{' | b'}' | b'/' | b'-' | b'\\' | b'|') => {
                Err(Error::Syntax("an unescaped class set syntax character"))
            }
            Ok(
                b'&' | b'!' | b'#' | b'$' | b'%' | b'*' | b'+' | b',' | b'.' | b':' | b';' | b'<'
                | b'=' | b'>' | b'?' | b'@' | b'^' | b'`' | b'~',
            ) if self.peek() == Some(unit) => {
                Err(Error::Syntax("a reserved double punctuator in a class"))
            }
            _ => Ok(self.point(unit)),
        }
    }

    /// The rest of an escape under `v`, after its `\`: a class escape or a
    /// property, possibly of strings, as a set; in a class, `\q{...}` too,
    /// and the reserved punctuators as themselves; otherwise a character.
    fn set_escape(&mut self, in_class: bool) -> Result<Operand, Error> {
        let unit = self.peek().ok_or(Error::Syntax("trailing backslash"))?;
        let set = match u8::try_from(unit) {
            Ok(b'd' | b'D') => CharacterSet::range(48, 58),
            Ok(b's' | b'S') => CharacterSet::from_ranges(vec![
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
            ]),
            // Under `i` WordCharacters adds the points that fold into it,
            // which folding takes back out.
            Ok(b'w' | b'W') => {
                CharacterSet::from_ranges(vec![(48, 58), (65, 91), (95, 96), (97, 123)])
            }
            Ok(b'p' | b'P') => {
                self.at += 1;
                return self.set_property(unit == u16::from(b'P'));
            }
            Ok(b'q') if in_class => {
                self.at += 1;
                return self.class_strings();
            }
            Ok(
                b'&' | b'-' | b'!' | b'#' | b'%' | b',' | b':' | b';' | b'<' | b'=' | b'>' | b'@'
                | b'`' | b'~',
            ) if in_class => {
                self.at += 1;
                return Ok(Operand::Char(u32::from(unit)));
            }
            _ => {
                return match self.escape(in_class)? {
                    ClassAtom::Point(point) => Ok(Operand::Char(point)),
                    ClassAtom::Set(_) | ClassAtom::ClosedSet(_) => {
                        Err(Error::Syntax("invalid escape"))
                    }
                };
            }
        };
        self.at += 1;
        let set = self.fold(set);
        let chars = if matches!(u8::try_from(unit), Ok(b'D' | b'S' | b'W')) {
            self.set_complement(&set)
        } else {
            set
        };
        Ok(Operand::Set(
            ClassSet {
                chars,
                strings: BTreeSet::new(),
            },
            false,
        ))
    }

    /// The rest of `\p{...}` or `\P{...}` under `v`: a property of code
    /// points, or one of the properties of strings, which `\P` cannot name.
    fn set_property(&mut self, negate: bool) -> Result<Operand, Error> {
        let (name, value) = self.property_name()?;
        if value.is_none()
            && let Some((singles, strings)) = nts_unicode::string_property(&name)
        {
            if negate {
                return Err(Error::Syntax("a negated property of strings"));
            }
            self.unicode_sets += 1;
            let chars =
                CharacterSet::from_ranges(singles.iter().map(|&(lo, hi)| (lo, hi + 1)).collect());
            let chars = self.fold(chars);
            let strings = strings
                .iter()
                .map(|string| self.fold_string(string.to_vec()))
                .collect();
            return Ok(Operand::Set(ClassSet { chars, strings }, true));
        }
        let ranges =
            nts_unicode::property_escape(&name, value.as_deref()).ok_or(INVALID_PROPERTY)?;
        self.unicode_sets += 1;
        let set = CharacterSet::from_ranges(ranges.iter().map(|&(lo, hi)| (lo, hi + 1)).collect());
        let set = self.fold(set);
        let chars = if negate {
            self.set_complement(&set)
        } else {
            set
        };
        Ok(Operand::Set(
            ClassSet {
                chars,
                strings: BTreeSet::new(),
            },
            false,
        ))
    }

    /// The rest of `\q{...}`, after its `q`: alternatives of class set
    /// characters, each one character or a string. It may contain strings
    /// when an alternative is empty or longer than one character.
    fn class_strings(&mut self) -> Result<Operand, Error> {
        if !self.eat(b'{') {
            return Err(Error::Syntax("invalid class string disjunction"));
        }
        let mut set = ClassSet::default();
        let mut strings = false;
        let mut string = Vec::new();
        loop {
            let unit = self
                .next()
                .ok_or(Error::Syntax("unterminated class string disjunction"))?;
            match u8::try_from(unit) {
                Ok(b'|' | b'}') => {
                    if let [point] = string[..] {
                        let single = self.fold(CharacterSet::point(point));
                        set.chars = set.chars.union(&single);
                    } else {
                        strings = true;
                        let folded = self.fold_string(std::mem::take(&mut string));
                        set.strings.insert(folded);
                    }
                    string.clear();
                    if unit == u16::from(b'}') {
                        return Ok(Operand::Set(set, strings));
                    }
                }
                Ok(b'\\') => match self.set_escape(true)? {
                    Operand::Char(point) => string.push(point),
                    Operand::Set(..) => {
                        return Err(Error::Syntax("a class escape in a class string"));
                    }
                },
                _ => {
                    let point = self.set_character(unit)?;
                    string.push(point);
                }
            }
        }
    }

    /// A complete `v` class as an atom: its strings, longest first, then
    /// its single characters, then the empty string, each closed over case
    /// under `i` (ECMA-262's `CompileAtom` for a class with strings).
    ///
    /// The strings are tried as a trie rather than one alternative each:
    /// the edges leaving a node are distinct folded characters, so at most
    /// one matches, and trying a node's continuations before its own end
    /// is longest first. `\p{RGI_Emoji}` is some 3,700 strings, which as a
    /// list of alternatives cost a choice per string at every position.
    fn class_set(&mut self, set: ClassSet, read: usize) -> Expr {
        if set.strings.is_empty() {
            let chars = self.close_case(set.chars);
            return self.consume(chars, read);
        }
        let mut root = Trie::default();
        for string in set.strings {
            let mut node = &mut root;
            for point in string {
                node = node.children.entry(point).or_default();
            }
            node.terminal = true;
        }
        // A single character that begins a longer string ends at that
        // string's first node instead of among the other single characters.
        for (&point, child) in &mut root.children {
            child.terminal |= set.chars.contains(point);
        }
        let starts = CharacterSet::from_ranges(
            root.children
                .keys()
                .map(|&point| (point, point + 1))
                .collect(),
        );
        let singles = set.chars.difference(&starts);
        let mut closed = self.close_trie(root);
        closed.leaves = closed.leaves.union(&self.close_case(singles));
        trie_expr(closed, self.unicode_sets > read)
    }

    fn close_trie(&mut self, node: Trie) -> ClosedTrie {
        let mut leaves = Vec::new();
        let mut branches = Vec::new();
        for (point, child) in node.children {
            let set = self.close_case(CharacterSet::point(point));
            if child.children.is_empty() {
                leaves.extend(set.0);
            } else {
                branches.push((set, self.close_trie(child)));
            }
        }
        ClosedTrie {
            terminal: node.terminal,
            branches,
            leaves: CharacterSet::from_ranges(leaves),
        }
    }

    fn class_atom(&mut self) -> Result<ClassAtom, Error> {
        if self.eat(b'\\') {
            self.escape(true)
        } else {
            let unit = self
                .next()
                .ok_or(Error::Syntax("unterminated character class"))?;
            Ok(ClassAtom::Point(self.point(unit)))
        }
    }

    fn class(&mut self) -> Result<CharacterSet, Error> {
        let negate = self.eat(b'^');
        let mut ranges = Vec::new();
        let mut closed = Vec::new();
        while !self.eat(b']') {
            let left = self.class_atom()?;
            if self.peek() == Some(u16::from(b'-'))
                && self.units.get(self.at + 1) != Some(&u16::from(b']'))
            {
                self.at += 1;
                let right = self.class_atom()?;
                let (ClassAtom::Point(start), ClassAtom::Point(end)) = (left, right) else {
                    return Err(if self.unicode {
                        Error::Syntax("a character class escape used as a range endpoint")
                    } else {
                        Error::Unsupported("a character class escape used as a range endpoint")
                    });
                };
                if start > end {
                    return Err(Error::Syntax("character-class range is out of order"));
                }
                ranges.push((start, end + 1));
            } else {
                match left {
                    ClassAtom::Point(point) => ranges.push((point, point + 1)),
                    ClassAtom::Set(set) => ranges.extend(set.0),
                    ClassAtom::ClosedSet(set) => closed.extend(set.0),
                }
            }
        }
        let mut set = self.close_case(CharacterSet::from_ranges(ranges));
        if !closed.is_empty() {
            closed.extend(set.0);
            set = CharacterSet::from_ranges(closed);
        }
        Ok(if negate {
            set.complement(self.domain())
        } else {
            set
        })
    }
}

const INVALID_PROPERTY: Error = Error::Syntax("invalid property name");

/// What a `v` class names: single characters, and strings of any other
/// length, folded under `i`.
#[derive(Default)]
struct ClassSet {
    chars: CharacterSet,
    strings: BTreeSet<Vec<u32>>,
}

impl ClassSet {
    fn union(mut self, other: Self) -> Self {
        self.chars = self.chars.union(&other.chars);
        self.strings.extend(other.strings);
        self
    }

    fn intersection(mut self, other: &Self) -> Self {
        self.chars = self.chars.intersection(&other.chars);
        self.strings.retain(|string| other.strings.contains(string));
        self
    }

    fn difference(mut self, other: &Self) -> Self {
        self.chars = self.chars.difference(&other.chars);
        self.strings
            .retain(|string| !other.strings.contains(string));
        self
    }
}

/// A class's strings by their code points; a node ends a string when
/// `terminal`.
#[derive(Default)]
struct Trie {
    terminal: bool,
    children: std::collections::BTreeMap<u32, Self>,
}

/// A [`Trie`] with each edge closed over case: the edges that continue,
/// and the union of those that only end a string.
struct ClosedTrie {
    terminal: bool,
    branches: Vec<(CharacterSet, Self)>,
    leaves: CharacterSet,
}

/// A trie's continuations, then its leaves, then its own end.
fn trie_expr(node: ClosedTrie, unicode_data: bool) -> Expr {
    let mut arms: Vec<Expr> = node
        .branches
        .into_iter()
        .map(|(set, child)| {
            let mut terms = vec![Expr::Consume { set, unicode_data }];
            match trie_expr(child, unicode_data) {
                Expr::Sequence(rest) => terms.extend(rest),
                rest => terms.push(rest),
            }
            Expr::Sequence(terms)
        })
        .collect();
    if !node.leaves.ranges().is_empty() || arms.is_empty() && !node.terminal {
        arms.push(Expr::Consume {
            set: node.leaves,
            unicode_data,
        });
    }
    if node.terminal {
        arms.push(Expr::Empty);
    }
    if arms.len() == 1 {
        arms.remove(0)
    } else {
        Expr::Alternatives(arms)
    }
}

enum Operand {
    Char(u32),
    /// A set, and whether its syntax may contain strings.
    Set(ClassSet, bool),
}

enum ClassAtom {
    Point(u32),
    Set(CharacterSet),
    /// A class escape whose set already respects canonicalization.
    ClosedSet(CharacterSet),
}

#[derive(Default)]
struct CaptureUsage {
    written: BTreeSet<u32>,
    read: BTreeSet<u32>,
}

impl CaptureUsage {
    fn visit(&mut self, expr: &Expr, inventory: &CaptureInventory) {
        match expr {
            Expr::Capture { index, body } => {
                self.written.insert(*index);
                self.visit(body, inventory);
            }
            Expr::Backreference { captures, at } => {
                self.read.extend(
                    captures
                        .iter()
                        .copied()
                        .filter(|&index| inventory.before(index, *at)),
                );
            }
            Expr::Alternatives(terms) | Expr::Sequence(terms) => {
                for term in terms {
                    self.visit(term, inventory);
                }
            }
            Expr::Group(body) => self.visit(body, inventory),
            Expr::Repeat { body, max, .. } if *max != Some(0) => self.visit(body, inventory),
            _ => {}
        }
    }
}

struct Graph<'a> {
    inventory: Option<&'a CaptureInventory>,
    captures: Vec<u32>,
    steps: Vec<Step>,
    state_slots: usize,
    /// Whether a step consumes a UCD set ([`Matcher::unicode_data`]).
    unicode_data: bool,
}

impl Graph<'_> {
    fn build<'a>(
        expr: &Expr,
        inventory: Option<&'a CaptureInventory>,
        captures: Vec<u32>,
    ) -> (Graph<'a>, usize) {
        let mut graph = Graph {
            inventory,
            state_slots: captures.len(),
            captures,
            steps: vec![Step::Accept],
            unicode_data: false,
        };
        let entry = graph.expr(expr, 0);
        (graph, entry)
    }

    fn add(&mut self, step: Step) -> usize {
        let id = self.steps.len();
        self.steps.push(step);
        id
    }

    fn expr(&mut self, expr: &Expr, next: usize) -> usize {
        match expr {
            Expr::Empty => next,
            Expr::Consume { set, unicode_data } => {
                self.unicode_data |= *unicode_data;
                self.add(Step::Consume {
                    set: set.clone(),
                    next,
                })
            }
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
                captures,
                body,
                min,
                max,
                greedy,
            } => self.repeat(body, captures, *min, *max, *greedy, next),
            Expr::Group(body) => self.expr(body, next),
            Expr::Capture { index, body } => self.capture(*index, body, next),
            Expr::Backreference { captures, at } => self.backreference(captures, *at, next),
        }
    }

    fn capture(&mut self, index: u32, body: &Expr, next: usize) -> usize {
        let Ok(slot) = self.captures.binary_search(&index) else {
            // test() observes the chosen span; only a backreference reads a capture.
            return self.expr(body, next);
        };
        let end = self.add(Step::Capture {
            slot,
            start: false,
            next,
        });
        let next = self.expr(body, end);
        self.add(Step::Capture {
            slot,
            start: true,
            next,
        })
    }

    fn backreference(&mut self, captures: &[u32], at: usize, mut next: usize) -> usize {
        let inventory = self.inventory.expect("a backreference has an inventory");
        // Duplicate names can only occur in disjoint alternatives. At most
        // one of these captures participated, and the rest match empty.
        for &index in captures
            .iter()
            .rev()
            .filter(|&&index| inventory.before(index, at))
        {
            if let Ok(slot) = self.captures.binary_search(&index) {
                next = self.add(Step::Backreference { slot, next });
            }
        }
        next
    }

    fn clear_captures(&mut self, captures: &Range<u32>, next: usize) -> usize {
        let start = self
            .captures
            .partition_point(|&index| index < captures.start);
        let end = self.captures.partition_point(|&index| index < captures.end);
        if start == end {
            next
        } else {
            self.add(Step::ClearCaptures {
                slots: start..end,
                next,
            })
        }
    }

    fn repeat(
        &mut self,
        body: &Expr,
        captures: &Range<u32>,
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
            let first = self.clear_captures(captures, first);
            let (preferred, second) = if greedy { (first, next) } else { (next, first) };
            self.steps[choice] = Step::Choice {
                first: preferred,
                second,
            };
            return if min == 1 { first } else { choice };
        }
        let slot = self.state_slots;
        self.state_slots += 1;
        let decision = self.add(Step::Accept);
        let advance = self.add(Step::AdvanceRepeat {
            slot,
            min,
            next: decision,
        });
        let body = self.expr(body, advance);
        let body = self.clear_captures(captures, body);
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
            'i' => IGNORE_CASE,
            'u' => UNICODE,
            'v' => UNICODE_SETS,
            'd' | 'm' | 's' => {
                unsupported.get_or_insert(flag);
                match flag {
                    'd' => 4,
                    'm' => 16,
                    _ => 32,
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
    let unicode = flags & (UNICODE | UNICODE_SETS) != 0;
    let mut parser = Parser {
        units: pattern,
        at: 0,
        captures: 1,
        inventory: None,
        unicode,
        canonicalization: folding(flags),
        unicode_sets: 0,
        sets: flags & UNICODE_SETS != 0,
    };
    let expr = parser.alternatives(0)?;
    if parser.peek().is_some() {
        return Err(Error::Syntax("unmatched closing parenthesis"));
    }
    Ok(ParsedLiteral {
        source: JsText::from_utf16(pattern.to_vec()),
        flags,
        capture_count: parser.captures,
        inventory: parser.inventory,
        expr,
    })
}

#[derive(Debug)]
pub struct ParsedLiteral {
    pub source: JsText,
    pub flags: u8,
    pub capture_count: u32,
    inventory: Option<CaptureInventory>,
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
        inventory,
        expr,
    } = parse_literal(token)?;
    // The prefilters search code units. Under `u` a character set is of
    // code points, so its search is for the units that can begin one.
    let image = |set: CharacterSet| {
        if flags & (UNICODE | UNICODE_SETS) == 0 {
            set
        } else {
            set.unit_image()
        }
    };
    let first = expr.first();
    let first = (!first.nullable).then(|| image(first.chars));
    let required = expr.required().map(image).filter(|set| {
        first
            .as_ref()
            .is_none_or(|first| set.width() < first.width())
    });
    let mut usage = CaptureUsage::default();
    let cannot_match = [&first, &required]
        .into_iter()
        .flatten()
        .any(|set| set.ranges().is_empty());
    if let Some(inventory) = &inventory
        && !cannot_match
    {
        usage.visit(&expr, inventory);
    }
    let captures: Vec<_> = usage.read.intersection(&usage.written).copied().collect();
    let (mut graph, mut entry) = Graph::build(&expr, inventory.as_ref(), captures);
    // Drop state if no reference can run, including after an infallible
    // earlier alternative. The generated search then needs no capture slots.
    if !graph.captures.is_empty()
        && !reach(&graph.steps, entry)
            .steps
            .iter()
            .any(|&index| matches!(graph.steps[index], Step::Backreference { .. }))
    {
        (graph, entry) = Graph::build(&expr, inventory.as_ref(), Vec::new());
    }
    let entry = graph.clear_captures(&(1..capture_count), entry);
    Ok(Matcher {
        source,
        flags,
        steps: graph.steps,
        entry,
        state_slots: graph.state_slots,
        capture_count,
        first,
        required,
        unicode_data: graph.unicode_data,
    })
}
