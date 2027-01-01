//! A declared predicate can narrow an erased value to dictionary storage
//! without having tested that storage. Prove what reaches the read, or stop
//! before interpreting the payload as a table.

mod json_sources;

use rustc_hash::{FxHashMap, FxHashSet};

use super::{
    BinOp, BlockId, Callee, Func, HirType, Licence, ManagedType, OpKind, Program, Terminator, UnOp,
    ValueId, claims, tags, verify,
};

pub(super) const TEST: &str = "nts_is_table";
pub(super) const WRONG: &str = "a value read as a dictionary, which it is not";

#[derive(Clone, Copy, PartialEq, Eq)]
struct Kind {
    tag: u32,
    array: bool,
}

impl Kind {
    const ARRAY: Self = Self {
        tag: tags::OBJECT,
        array: true,
    };
    const OTHER_OBJECT: Self = Self::tag(tags::OBJECT);

    const fn tag(tag: u32) -> Self {
        Self { tag, array: false }
    }
}

/// A table needs checking against all the other storage kinds that can be
/// erased. Untyped forwarding is not a new source. A source from outside the
/// program, on the other hand, can introduce any kind.
fn alternatives(program: &Program) -> Vec<Kind> {
    let sources = program.slot_sources();
    let opaque = sources.opaque_erasure || sources.boundary.iter().any(|ty| can_hold_object(ty));
    let types = &sources.erased_types;
    // Scalars and absences can also be constructed directly in a tagged slot.
    let mut kinds: Vec<_> = [
        tags::NULL,
        tags::UNDEFINED,
        tags::BOOLEAN,
        tags::NUMBER,
        tags::STRING,
        tags::BIGINT,
        tags::SYMBOL,
        tags::FUNCTION,
    ]
    .into_iter()
    .map(Kind::tag)
    .collect();
    if opaque || types.iter().any(|ty| supplies_array(ty)) {
        kinds.push(Kind::ARRAY);
    }
    if opaque || types.iter().any(|ty| supplies_other_object(ty)) {
        kinds.push(Kind::OTHER_OBJECT);
    }
    kinds.extend(
        [
            tags::HANDLE_GOBJECT,
            tags::HANDLE_OBJC,
            tags::HANDLE_COM,
            tags::HANDLE_HOST,
        ]
        .into_iter()
        .map(Kind::tag)
        .filter(|kind| {
            opaque
                || types
                    .iter()
                    .any(|ty| tags::of_representation(ty) == Some(kind.tag))
        }),
    );
    kinds
}

fn can_hold_object(ty: &HirType) -> bool {
    match ty {
        HirType::Erased => true,
        HirType::PossiblyUndefined(payload) => can_hold_object(payload),
        HirType::Managed(managed) => tags::of_reference(managed) >= tags::OBJECT,
        HirType::NativePointer(pointer) => tags::erased_handle_tag(pointer).is_some(),
        _ => false,
    }
}

fn supplies_array(ty: &HirType) -> bool {
    match ty {
        HirType::PossiblyUndefined(payload) => supplies_array(payload),
        // A tuple has an object layout but passes Array.isArray.
        HirType::Managed(ManagedType::Array(_) | ManagedType::Object(_)) => true,
        _ => false,
    }
}

fn supplies_other_object(ty: &HirType) -> bool {
    match ty {
        HirType::PossiblyUndefined(payload)
        | HirType::Managed(ManagedType::Array(payload) | ManagedType::Set(payload)) => {
            supplies_other_object(payload) || matches!(ty, HirType::Managed(ManagedType::Set(_)))
        }
        HirType::Managed(ManagedType::Table(key, payload)) => {
            supplies_other_object(key) || supplies_other_object(payload)
        }
        HirType::Managed(managed) => tags::of_reference(managed) == tags::OBJECT,
        _ => false,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Read {
    value: ValueId,
    null: bool,
    undefined: bool,
}

impl Read {
    fn of(func: &Func, id: ValueId) -> Option<Self> {
        let OpKind::Unerase {
            value,
            licence: Licence::NarrowedDictionary { null, undefined },
            ..
        } = func.value(id).kind
        else {
            return None;
        };
        Some(Self {
            value,
            null,
            undefined,
        })
    }

    fn accepts(self, kind: Kind) -> bool {
        (self.null && kind.tag == tags::NULL) || (self.undefined && kind.tag == tags::UNDEFINED)
    }
}

pub(super) fn guard(program: &mut Program) {
    if !program.funcs.iter().any(|func| {
        func.blocks
            .iter()
            .flat_map(|block| &block.ops)
            .any(|&id| Read::of(func, id).is_some())
    }) {
        return;
    }
    let kinds = alternatives(program);
    let json = super::json_trees::builds_one(program).then(|| json_sources::Sources::of(program));
    let functions: FxHashMap<_, _> = program
        .funcs
        .iter()
        .map(|func| (func.name.as_str(), func))
        .collect();
    let plans: Vec<_> = program
        .funcs
        .iter()
        .enumerate()
        .map(|(at, func)| {
            plan(
                func,
                &functions,
                &kinds,
                json.as_ref().map(|facts| (facts, at)),
            )
        })
        .collect();
    for (func, plan) in program.funcs.iter_mut().zip(plans) {
        for site in plan.into_iter().rev() {
            if let OpKind::Unerase { licence, .. } = &mut func.values[site.id.0 as usize].kind {
                *licence = Licence::Proved;
            }
            if let Some(read) = site.check {
                insert(func, site.block, site.position, site.id, read);
            }
        }
    }
}

struct Site {
    id: ValueId,
    block: BlockId,
    position: usize,
    check: Option<Read>,
}

/// Only a branch edge that all arrivals cross can rule out a storage kind.
struct Paths {
    dominators: Vec<Option<BlockId>>,
    entering: Vec<Option<(ValueId, bool)>>,
}

impl Paths {
    fn of(func: &Func) -> Self {
        let mut edges = vec![0; func.blocks.len()];
        let mut entering = vec![None; func.blocks.len()];
        for block in &func.blocks {
            for target in verify::successors_with_rejections(func, block) {
                edges[target.0 as usize] += 1;
            }
            if let Terminator::Branch {
                cond,
                then_target,
                else_target,
                ..
            } = block.terminator
            {
                entering[then_target.0 as usize] = Some((cond, true));
                entering[else_target.0 as usize] = Some((cond, false));
            }
        }
        for (incoming, count) in entering.iter_mut().zip(edges) {
            if count != 1 {
                *incoming = None;
            }
        }
        entering[0] = None;
        let reachable = verify::reachable_blocks(func);
        let dominators = verify::dominators_with_rejections(func, &reachable);
        Self {
            dominators,
            entering,
        }
    }

    fn ancestors(&self, block: BlockId) -> impl Iterator<Item = BlockId> + use<'_> {
        std::iter::successors(Some(block), |block| self.dominators[block.0 as usize])
    }
}

fn plan(
    func: &Func,
    functions: &FxHashMap<&str, &Func>,
    kinds: &[Kind],
    json: Option<(&json_sources::Sources, usize)>,
) -> Vec<Site> {
    let mut paths = None;
    let mut checked: FxHashMap<BlockId, FxHashSet<Read>> = FxHashMap::default();
    let mut sites = Vec::new();
    let mut parsed = FxHashMap::default();
    for (index, block) in func.blocks.iter().enumerate() {
        let at = claims::block_id(index);
        let mut before_rejection = true;
        for (position, &id) in block.ops.iter().enumerate() {
            before_rejection &= !matches!(func.value(id).kind, OpKind::Suspend { .. });
            let Some(read) = Read::of(func, id) else {
                continue;
            };
            let paths = paths.get_or_insert_with(|| Paths::of(func));
            let only_json = *parsed.entry(read.value).or_insert_with(|| {
                json.is_some_and(|(sources, at)| sources.only_json(at, read.value))
            });
            let safe = matches!(func.value(read.value).kind, OpKind::Erase { value, .. }
                if matches!(func.value(value).ty, HirType::Managed(ManagedType::Table(..)))
                && matches!(func.value(read.value).kind, OpKind::Erase { absent: super::Absent::Impossible, .. }))
                || kinds.iter().all(|&kind| {
                    read.accepts(kind)
                        || only_json && !json_can_make(kind)
                        || excludes(func, functions, paths, at, read, kind)
                });
            let needs = !safe
                && !paths.ancestors(at).any(|ancestor| {
                    checked
                        .get(&ancestor)
                        .is_some_and(|reads| reads.contains(&read))
                });
            if needs && before_rejection {
                checked.entry(at).or_default().insert(read);
            }
            sites.push(Site {
                id,
                block: at,
                position,
                check: needs.then_some(read),
            });
        }
    }
    sites
}

fn json_can_make(kind: Kind) -> bool {
    kind.array
        || matches!(
            kind.tag,
            tags::UNDEFINED | tags::NULL | tags::BOOLEAN | tags::NUMBER | tags::STRING
        )
}

fn excludes(
    func: &Func,
    functions: &FxHashMap<&str, &Func>,
    paths: &Paths,
    block: BlockId,
    read: Read,
    kind: Kind,
) -> bool {
    let predicate = Predicate {
        func,
        functions,
        value: read.value,
        kind,
    };
    paths.ancestors(block).any(|ancestor| {
        paths.entering[ancestor.0 as usize].is_some_and(|(cond, taken)| {
            predicate.answer(cond, &FxHashMap::default(), &mut 128) == Some(Answer::Bool(!taken))
        })
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Answer<'a> {
    Bool(bool),
    Int(i128),
    Text(&'a str),
}

struct Predicate<'a> {
    func: &'a Func,
    functions: &'a FxHashMap<&'a str, &'a Func>,
    value: ValueId,
    kind: Kind,
}

impl<'a> Predicate<'a> {
    /// Evaluate only observations whose value follows from the tested SSA
    /// value. Unknown computations give no proof. A bounded walk also leaves
    /// loops and recursive predicates to the ordinary run-time test.
    fn answer(
        &self,
        id: ValueId,
        known: &FxHashMap<ValueId, Answer<'a>>,
        fuel: &mut u32,
    ) -> Option<Answer<'a>> {
        *fuel = fuel.checked_sub(1)?;
        if let Some(&answer) = known.get(&id) {
            return Some(answer);
        }
        let mut get = |id| self.answer(id, known, fuel);
        match &self.func.value(id).kind {
            OpKind::ConstBool(value) => Some(Answer::Bool(*value)),
            OpKind::ConstInt(value) => Some(Answer::Int(*value)),
            OpKind::ConstString(value) => Some(Answer::Text(value.as_utf8()?)),
            OpKind::TagOf { value } if *value == self.value => {
                Some(Answer::Int(self.kind.tag.into()))
            }
            OpKind::Convert(value) if self.func.value(id).ty == self.func.value(*value).ty => {
                get(*value)
            }
            OpKind::Unary {
                op: UnOp::Not,
                operand,
            } => Some(Answer::Bool(!boolean(get(*operand)?)?)),
            OpKind::Binary { op, lhs, rhs } => binary(*op, get(*lhs)?, get(*rhs)?),
            OpKind::Call {
                callee: Callee::External(name),
                args,
                ..
            } => match (name.as_str(), args.as_slice()) {
                ("nts_is_array", [value]) if *value == self.value => {
                    Some(Answer::Bool(self.kind.array))
                }
                ("nts_tag_name", [value]) => {
                    let Answer::Int(tag) = get(*value)? else {
                        return None;
                    };
                    Some(Answer::Text(
                        tags::spelling(u32::try_from(tag).ok()?).unwrap_or("object"),
                    ))
                }
                _ => None,
            },
            OpKind::Call {
                callee: Callee::Direct(name),
                args,
                ..
            } if args.contains(&self.value) => {
                let func = *self.functions.get(name.as_str())?;
                let param = u32::try_from(args.iter().position(|&arg| arg == self.value)?).ok()?;
                let value = func.entry().ops.iter().copied().find(
                    |&op| matches!(func.value(op).kind, OpKind::Param(index) if index == param),
                )?;
                Self {
                    func,
                    value,
                    ..*self
                }
                .returns(fuel)
            }
            _ => None,
        }
    }

    fn returns(&self, fuel: &mut u32) -> Option<Answer<'a>> {
        let mut known = FxHashMap::default();
        let mut at = BlockId(0);
        let mut visited = FxHashSet::default();
        while visited.insert(at) {
            *fuel = fuel.checked_sub(1)?;
            let (target, args) = match &self.func.blocks[at.0 as usize].terminator {
                Terminator::Jump { target, args } => (target, args),
                Terminator::Branch {
                    cond,
                    then_target,
                    then_args,
                    else_target,
                    else_args,
                } => {
                    if boolean(self.answer(*cond, &known, fuel)?)? {
                        (then_target, then_args)
                    } else {
                        (else_target, else_args)
                    }
                }
                Terminator::Return(Some(answer)) => return self.answer(*answer, &known, fuel),
                _ => return None,
            };
            let params = &self.func.blocks[target.0 as usize].params;
            let incoming: Vec<_> = args
                .iter()
                .map(|&arg| self.answer(arg, &known, fuel))
                .collect();
            for (&param, value) in params.iter().zip(incoming) {
                known.remove(&param);
                known.extend(value.map(|value| (param, value)));
            }
            at = *target;
        }
        None
    }
}

fn boolean(value: Answer<'_>) -> Option<bool> {
    match value {
        Answer::Bool(value) => Some(value),
        _ => None,
    }
}

fn binary<'a>(op: BinOp, lhs: Answer<'a>, rhs: Answer<'a>) -> Option<Answer<'a>> {
    if std::mem::discriminant(&lhs) != std::mem::discriminant(&rhs) {
        return None;
    }
    let yes = match (op, lhs, rhs) {
        (BinOp::Eq, _, _) => lhs == rhs,
        (BinOp::Ne, _, _) => lhs != rhs,
        (BinOp::Lt, Answer::Int(a), Answer::Int(b)) => a < b,
        (BinOp::Le, Answer::Int(a), Answer::Int(b)) => a <= b,
        (BinOp::Gt, Answer::Int(a), Answer::Int(b)) => a > b,
        (BinOp::Ge, Answer::Int(a), Answer::Int(b)) => a >= b,
        (BinOp::BitAnd, Answer::Bool(a), Answer::Bool(b)) => a && b,
        (BinOp::BitOr, Answer::Bool(a), Answer::Bool(b)) => a || b,
        _ => return None,
    };
    Some(Answer::Bool(yes))
}

fn insert(func: &mut Func, at: BlockId, position: usize, id: ValueId, read: Read) {
    let origin = func.value(id).origin.clone();
    let mut build = claims::Build { func, origin };
    let rest = build.block();
    let stop = build.block();
    build.split(at, position, rest);
    let table = build.push(
        at,
        OpKind::Call {
            callee: Callee::External(TEST.to_owned()),
            args: vec![read.value],
            frame: None,
        },
        HirType::Bool,
    );
    let mut accepts = table;
    if read.null || read.undefined {
        let tag = build.push(at, OpKind::TagOf { value: read.value }, claims::TAG);
        for allowed in [
            read.null.then_some(tags::NULL),
            read.undefined.then_some(tags::UNDEFINED),
        ]
        .into_iter()
        .flatten()
        {
            let absent = build.compare(at, tag, allowed);
            accepts = build.push(
                at,
                OpKind::Binary {
                    op: BinOp::BitOr,
                    lhs: accepts,
                    rhs: absent,
                },
                HirType::Bool,
            );
        }
    }
    build.end(at, claims::branch(accepts, rest, stop));
    build.stop(stop, WRONG);
}
