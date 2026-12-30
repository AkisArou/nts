//! `JSON.stringify`'s third argument: the text with a gap at every level.
//!
//! A fixed numeric gap and a bounded writer graph put line breaks and spaces
//! in the writers' own literals. When the gap or depth is only known at run
//! time, the runtime opens up the compact text (`nts_json_indent`).

use super::{Named, Plan, QUOTE, STRING, Shape, Value, Writer};
use nts_diagnostics::Diagnostic;
use nts_semantic_schema::NodeId;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::hir::lower::{FuncBuilder, HirType, OpKind, ValueId};
use crate::hir::runtime::STRING_JOIN_LIMIT_TYPE;

/// The longest gap there is (25.5.2.1, steps 7 and 8).
const LONGEST: u8 = 10;

/// [`LONGEST`] of them.
const SPACES: &str = "          ";

#[derive(Clone, Copy)]
pub(super) enum Gap {
    Compact,
    Fixed(usize),
    Computed(ValueId),
}

/// Bound the number of copies of any writer and the size of its whitespace
/// literals. A call with deeper types uses the general formatter throughout.
const MAX_DEPTH: usize = 8;

#[derive(Debug, Clone, Copy)]
pub(super) struct Indent {
    width: usize,
    depth: usize,
}

/// A copy of the original writer, whose planning name also identifies its
/// array storage when lowering settles the slot type.
#[derive(Debug, Clone)]
pub(super) struct Specialization {
    pub(super) base: String,
    pub(super) indent: Indent,
}

impl Indent {
    fn line(self, depth: usize, text: &mut String) {
        text.push('\n');
        text.extend(std::iter::repeat_n(' ', self.width * depth));
    }

    pub(super) fn item(self, text: &mut String) {
        self.line(self.depth + 1, text);
    }

    pub(super) fn close(self, text: &mut String) {
        self.line(self.depth, text);
    }
}

/// Specialize reachable containers. An object dispatcher is at its owner's
/// depth, while a field, tuple slot or array element is one level deeper.
/// The quote writer is shared because a string's own spelling never changes.
pub(super) fn specialize(
    plan: &Plan,
    width: usize,
    writers: &[(String, Shape)],
    site: NodeId,
) -> Option<(Plan, Vec<Writer>)> {
    let shapes: FxHashMap<_, _> = writers
        .iter()
        .map(|(name, shape)| (name.as_str(), shape))
        .collect();
    let mut pending = Vec::new();
    let mut plan = plan.clone();
    retarget(&mut plan, width, 0, &mut pending);
    let mut made = FxHashSet::default();
    let mut copies = Vec::new();
    while let Some((base, name, depth)) = pending.pop() {
        if !made.insert(name.clone()) {
            continue;
        }
        if depth >= MAX_DEPTH {
            return None;
        }
        let mut shape = (*shapes.get(base.as_str())?).clone();
        match &mut shape {
            Shape::Object { members, .. } => {
                for member in members {
                    retarget(&mut member.plan, width, depth + 1, &mut pending);
                }
            }
            Shape::Array { element, .. } | Shape::Table { element } => {
                retarget(element, width, depth + 1, &mut pending);
            }
            Shape::Dispatch { owners, .. } => {
                for (_, owner) in owners {
                    pending.push(target(owner, width, depth));
                }
            }
            Shape::Quote | Shape::Walk(_) => return None,
        }
        copies.push(Writer {
            name,
            shape,
            site,
            specialization: Some(Specialization {
                base,
                indent: Indent { width, depth },
            }),
        });
    }
    if shapes.contains_key(QUOTE) {
        copies.push(Writer {
            name: QUOTE.to_owned(),
            shape: Shape::Quote,
            site,
            specialization: None,
        });
    }
    Some((plan, copies))
}

fn retarget(
    plan: &mut Plan,
    width: usize,
    depth: usize,
    pending: &mut Vec<(String, String, usize)>,
) {
    let named = match &mut plan.value {
        Value::Object { dispatcher } => dispatcher,
        Value::Array { writer } | Value::Table { writer } => writer,
        _ => return,
    };
    pending.push(target(named, width, depth));
}

fn target(named: &mut Named, width: usize, depth: usize) -> (String, String, usize) {
    let name = format!("{}#indent{width}x{depth}", named.name);
    let base = std::mem::replace(&mut named.name, name.clone());
    (base, name, depth)
}

impl FuncBuilder<'_> {
    /// Evaluate `space` once. Numeric constants use the same truncation and
    /// clamp to ten units as a computed gap.
    ///
    /// A number asks for that many spaces and a string for its own first ten
    /// units, which is one question: the units before a bound, of ten spaces
    /// or of the string. `substring` reads a bound as the specification reads
    /// `space`: truncated, `NaN` and anything negative as zero.
    pub(super) fn json_gap(&mut self, space: NodeId) -> Result<Gap, Diagnostic> {
        if self.is_a_written_absence(space) {
            return Ok(Gap::Compact);
        }
        let value = self.lower_expression(space)?;
        let width = match self.values[value.0 as usize].kind {
            OpKind::ConstInt(n) => usize::try_from(n.clamp(0, i128::from(LONGEST))).ok(),
            OpKind::ConstFloat(n) => Some(usize::from(
                (1..=LONGEST)
                    .rfind(|&width| n >= f64::from(width))
                    .unwrap_or_default(),
            )),
            _ => None,
        };
        if let Some(width) = width {
            return Ok(if width == 0 {
                Gap::Compact
            } else {
                Gap::Fixed(width)
            });
        }
        let origin = self.origin(space);
        let (text, end) = match self.values[value.0 as usize].ty.clone() {
            HirType::Int { .. } | HirType::Float { .. } => {
                let spaces = self.push(OpKind::ConstString(SPACES.into()), STRING, origin.clone());
                (spaces, self.coerce(value, &HirType::NUMBER, space)?)
            }
            ty if ty == STRING
                && self
                    .absences_of(space)
                    .is_some_and(|absent| absent.is_empty()) =>
            {
                let end = self.push(
                    OpKind::ConstFloat(f64::from(LONGEST)),
                    HirType::NUMBER,
                    origin.clone(),
                );
                (value, end)
            }
            _ => {
                return Err(self.unsupported(
                    space,
                    "`JSON.stringify` with an indent that is neither a number nor a string",
                ));
            }
        };
        let start = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
        Ok(Gap::Computed(self.runtime_call(
            "nts_str_substring",
            vec![text, start, end],
            STRING,
            origin,
        )))
    }

    /// `text` with `gap` at every level, which throws past the string limit.
    pub(super) fn json_indented(
        &mut self,
        id: NodeId,
        text: ValueId,
        gap: Gap,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(id);
        let gap = match gap {
            Gap::Compact => return Ok(text),
            Gap::Fixed(width) => self.push(
                OpKind::ConstString(SPACES[..width].into()),
                STRING,
                origin.clone(),
            ),
            Gap::Computed(gap) => gap,
        };
        let limit = self.push(
            OpKind::ConstInt(i128::from(self.string_limit().units())),
            STRING_JOIN_LIMIT_TYPE,
            origin.clone(),
        );
        let result = self.runtime_call("nts_json_indent", vec![text, gap, limit], STRING, origin);
        self.guard_refusal(id, result)?;
        Ok(result)
    }
}
