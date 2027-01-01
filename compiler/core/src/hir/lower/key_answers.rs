//! The functions that answer whether an object has a key.
//!
//! An answer tests each kind of object the value may be, and where the source
//! says no more than `object` that is every type of the program. So the sites
//! that ask one question of one set of objects call one function, and the
//! program grows with the types it has, not with those times its questions.
//! What needs no test is answered where it is asked.
//!
//! A function here runs none of the program's code, writes nothing and throws
//! nothing: a site tests for `undefined` and `null`, and converts its key,
//! before it calls. The one other thing it does is stop by name.

use std::cell::RefCell;
use std::rc::Rc;

use super::layout_keys::{Kind, Reach};
use super::open_key_access::FixedSlot;
use super::own_key_calls::Question;
use super::{
    Callee, Copy, Diagnostic, Facts, Func, FuncBuilder, HirType, LayoutCollector, Lowered,
    LoweringSnapshot, ManagedType, NodeId, OpKind, Param, ParamShape, Shared, Substitution,
    Terminator, TypeId, ValueId,
};

/// The key a question names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Asked {
    /// A string only the run knows, which the answer is given.
    Text,
    /// Read the stored field the text names.
    Read,
    /// Read a statically named field stored at its own slot in each layout.
    ReadFixed(Vec<Kind<FixedSlot>>),
    /// Store in the field the text names.
    Write(HirType),
    /// The name the source writes.
    Name(String),
    /// The one symbol the source names, or any.
    Symbol(Option<TypeId>),
}

impl Asked {
    fn takes_text(&self) -> bool {
        matches!(self, Self::Text | Self::Read | Self::Write(_))
    }

    fn result(&self) -> HirType {
        match self {
            Self::Read | Self::ReadFixed(_) => HirType::Erased,
            _ => HirType::Bool,
        }
    }

    fn prefix(&self) -> &'static str {
        match self {
            Self::Write(_) => "¢storeKey",
            Self::ReadFixed(_) => READ_FIELD,
            _ => NAME,
        }
    }
}

/// One question of one set of objects.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Inquiry {
    pub(super) question: Question,
    pub(super) asked: Asked,
    pub(super) reach: Reach,
}

/// An inquiry as a function answers it: of a value of one representation, in
/// one copy of a generic where the types it reaches may be the copy's.
#[derive(Debug, Clone, PartialEq)]
struct Contract {
    inquiry: Inquiry,
    object: HirType,
    substitution: Substitution,
    sources: crate::hir::generics::Sources,
}

#[derive(Debug)]
struct Answer {
    name: String,
    contract: Contract,
    /// The first site that asked, and the suffix of its copy.
    site: NodeId,
    suffix: String,
}

/// The answers one lowering's sites asked for, its specialized builders' among
/// them.
#[derive(Clone, Default)]
pub(super) struct Registry(Rc<RefCell<Vec<Rc<Answer>>>>);

/// Whether `name` is a function of this module's. One is asked for before it is
/// written, so what follows calls while bodies are still being lowered knows it
/// by its name.
pub(super) fn is_an_answer(name: &str) -> bool {
    name.starts_with(NAME) || is_fixed_field_answer(name)
}

pub(super) fn is_fixed_field_answer(name: &str) -> bool {
    name.starts_with(READ_FIELD)
}

/// No name a program declares starts with it.
const NAME: &str = "¢has";
const READ_FIELD: &str = "¢readField";

impl FuncBuilder<'_> {
    fn contract_of(&self, inquiry: &Inquiry, object: ValueId) -> Contract {
        // Any object of the program is the same set in every copy.
        let (substitution, sources) = match inquiry.reach {
            Reach::Any => <_>::default(),
            Reach::Held(_) => (self.substitution.clone(), self.sources.clone()),
        };
        Contract {
            inquiry: inquiry.clone(),
            object: self.values[object.0 as usize].ty.clone(),
            substitution,
            sources,
        }
    }

    /// Whether a site before this one asked `inquiry` of what `object` is.
    pub(super) fn is_answered(&self, inquiry: &Inquiry, object: ValueId) -> bool {
        let contract = self.contract_of(inquiry, object);
        self.key_answers
            .0
            .borrow()
            .iter()
            .any(|answer| answer.contract == contract)
    }

    fn name_of_an_answer(&self, id: NodeId, contract: Contract) -> String {
        let mut answers = self.key_answers.0.borrow_mut();
        if let Some(known) = answers.iter().find(|answer| answer.contract == contract) {
            return known.name.clone();
        }
        let name = format!("{}{}", contract.inquiry.asked.prefix(), answers.len());
        let suffix = match contract.inquiry.reach {
            Reach::Any => String::new(),
            Reach::Held(_) => self.suffix.clone(),
        };
        answers.push(Rc::new(Answer {
            name: name.clone(),
            contract,
            site: id,
            suffix,
        }));
        name
    }

    /// Call the function that answers `inquiry`, with its additional operands.
    pub(super) fn call_an_answer(
        &mut self,
        id: NodeId,
        inquiry: &Inquiry,
        object: ValueId,
        operands: impl IntoIterator<Item = ValueId>,
    ) -> ValueId {
        let contract = self.contract_of(inquiry, object);
        let name = self.name_of_an_answer(id, contract);
        let mut args = vec![object];
        args.extend(operands);
        self.push(
            OpKind::Call {
                callee: Callee::Direct(name),
                args,
                frame: None,
            },
            inquiry.asked.result(),
            self.origin(id),
        )
    }
}

/// Write every function the program's sites asked for.
pub(super) fn lower_answers(
    layouts: &mut LayoutCollector,
    snapshot: &LoweringSnapshot<'_>,
    shared: &Shared,
    lowered: &mut Lowered,
    wanted: &mut std::collections::BTreeSet<usize>,
) {
    let mut index = 0;
    loop {
        let answer = shared.key_answers.0.borrow().get(index).cloned();
        let Some(answer) = answer else { break };
        index += 1;
        let mut builder = shared.builder(
            snapshot,
            super::NO_FOREIGN.get_or_init(rustc_hash::FxHashMap::default),
            Copy {
                substitution: answer.contract.substitution.clone(),
                sources: answer.contract.sources.clone(),
                suffix: answer.suffix.clone(),
                ..Copy::default()
            },
        );
        match write(&mut builder, &answer) {
            Ok(function) => lowered.program.funcs.push(function),
            Err(diagnostic) => {
                lowered
                    .program
                    .uncompiled
                    .push(crate::hir::Uncompiled::refused(
                        answer.name.clone(),
                        diagnostic.message.clone(),
                    ));
                lowered.diagnostics.push(diagnostic);
            }
        }
        builder.harvest(wanted, &mut lowered.arrivals);
        layouts.collect(&mut lowered.program, builder.layouts.into_layouts());
    }
}

fn write(builder: &mut FuncBuilder<'_>, answer: &Answer) -> Result<Func, Diagnostic> {
    let Contract {
        inquiry, object, ..
    } = &answer.contract;
    let origin = builder.origin(answer.site);
    let mut declared = vec![("object", object.clone())];
    if inquiry.asked.takes_text() {
        declared.push(("key", HirType::Managed(ManagedType::String)));
    }
    if let Asked::Write(ty) = &inquiry.asked {
        declared.push(("value", ty.clone()));
    }
    let mut params = Vec::new();
    let mut values = Vec::new();
    for (at, (name, ty)) in (0..).zip(declared) {
        values.push(builder.push(OpKind::Param(at), ty.clone(), origin.clone()));
        params.push(Param {
            name: name.to_owned(),
            shape: ParamShape::Ordinary,
            ty,
            origin: origin.clone(),
            known: Facts::TOP,
            written: None,
        });
    }
    let result = inquiry.asked.result();
    builder.returns = result.clone();
    let value = match &inquiry.asked {
        Asked::Read | Asked::Write(_) => builder.access_open_key(
            answer.site,
            values[0],
            values[1],
            &inquiry.reach,
            values.get(2).copied(),
        )?,
        Asked::ReadFixed(shapes) => {
            builder.read_fixed_field(answer.site, values[0], shapes.clone())?
        }
        _ => builder.answer_here(answer.site, values[0], inquiry, values.get(1).copied())?,
    };
    if !builder.is_terminated() {
        builder.terminate(Terminator::Return(Some(value)));
    }
    Ok(builder.finish(answer.name.clone(), params, result, origin, false))
}
