//! What something outside the program can fill or read, given a type.
//!
//! A host that is handed a `number[][]` reads doubles out of its rows, and one
//! that makes a `{ items: number[] }` writes doubles into its field. So a type
//! at the program's boundary settles every array inside it, however deep: an
//! element, a field, what a promise settles with, what a method takes.

use rustc_hash::{FxHashMap, FxHashSet};

use super::super::{Func, HirType, Layout, ManagedType, Program, TypeId, runtime};
use super::element;

/// The types a host has been given so far, each walked once however many
/// places name it.
pub(super) struct Host<'a> {
    program: &'a Program,
    pub(super) functions: &'a FxHashMap<&'a str, usize>,
    layouts: FxHashMap<TypeId, usize>,
    /// The layouts extending or implementing each type, whose methods a call
    /// through it reaches. A closure's class extends its signature's.
    under: FxHashMap<TypeId, Vec<usize>>,
    given: FxHashSet<HirType>,
    /// The runtime's own helpers. One of these moves what a container holds as
    /// references, and reads an array inside it by that array's own descriptor
    /// if at all, so only an array it takes or answers itself is read at a
    /// width. Any other external function is somebody else's code.
    runtime: FxHashSet<&'static str>,
}

impl<'a> Host<'a> {
    pub(super) fn of(program: &'a Program, functions: &'a FxHashMap<&'a str, usize>) -> Self {
        let mut layouts = FxHashMap::default();
        let mut under: FxHashMap<TypeId, Vec<usize>> = FxHashMap::default();
        for (at, layout) in program.layouts.iter().enumerate() {
            for &ty in &layout.types {
                layouts.entry(ty).or_insert(at);
            }
            for &above in layout.base.iter().chain(&layout.interfaces) {
                under.entry(above).or_default().push(at);
            }
        }
        Self {
            program,
            functions,
            layouts,
            under,
            given: FxHashSet::default(),
            runtime: runtime::helper_names().collect(),
        }
    }

    /// Whether `name` is a function neither this program nor the runtime has.
    pub(super) fn has(&self, name: &str) -> bool {
        !self.runtime.contains(name)
    }

    /// The element types of the arrays inside a value of `ty`, but for those a
    /// type given before already reached. An array that is itself at the
    /// boundary has a place of its own, and is not one of them.
    pub(super) fn inside(&mut self, ty: &HirType) -> Vec<HirType> {
        let mut found = Vec::new();
        let mut pending = Vec::new();
        self.contents(ty, &mut pending);
        while let Some(ty) = pending.pop() {
            if let Some(element) = element(&ty) {
                found.push(element.clone());
            } else {
                self.contents(&ty, &mut pending);
            }
        }
        found
    }

    /// What a value of `ty` holds, for a type not given before.
    fn contents(&mut self, ty: &HirType, into: &mut Vec<HirType>) {
        if !matches!(ty, HirType::PossiblyUndefined(_) | HirType::Managed(_))
            || element(ty).is_some()
            || !self.given.insert(ty.clone())
        {
            return;
        }
        match ty {
            HirType::PossiblyUndefined(inner)
            | HirType::Managed(
                ManagedType::Array(inner) | ManagedType::Promise(inner) | ManagedType::Set(inner),
            ) => into.push((**inner).clone()),
            HirType::Managed(ManagedType::Map(key, value) | ManagedType::Table(key, value)) => {
                into.extend([(**key).clone(), (**value).clone()]);
            }
            HirType::Managed(ManagedType::Object(id)) => self.object(*id, into),
            _ => {}
        }
    }

    /// An object's fields, and what its methods take and answer.
    fn object(&self, ty: TypeId, into: &mut Vec<HirType>) {
        let program = self.program;
        if let Some(face) = program.signature_faces.get(&ty) {
            into.extend(face.params.iter().filter_map(|part| part.ty.clone()));
            into.extend(face.returns.clone());
        }
        let Some(&at) = self.layouts.get(&ty) else {
            return;
        };
        let layout = &program.layouts[at];
        into.extend(layout.fields.iter().map(|field| field.ty.clone()));
        let mut seen = FxHashSet::from_iter([at]);
        let mut called = vec![at];
        while let Some(at) = called.pop() {
            let layout = &program.layouts[at];
            into.extend(self.methods(layout));
            let below = layout.types.iter().filter_map(|ty| self.under.get(ty));
            called.extend(below.flatten().filter(|&&at| seen.insert(at)));
        }
    }

    fn methods(&self, layout: &'a Layout) -> impl Iterator<Item = HirType> + '_ {
        layout
            .methods
            .values()
            .filter_map(|name| self.functions.get(name.as_str()))
            .flat_map(|&at| signature(&self.program.funcs[at]))
    }
}

/// What a caller through a method table passes and is answered. The receiver
/// comes first and is what the caller already holds: the class it is lowered as
/// is the implementation's, whose own fields and captures are the program's.
fn signature(func: &Func) -> impl Iterator<Item = HirType> + '_ {
    func.params
        .iter()
        .skip(1)
        .map(|param| param.ty.clone())
        .chain([func.return_type.clone()])
}
