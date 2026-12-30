use std::collections::BTreeMap;

use nts_codegen_common::regexp::{Membership, Pool as Matchers};
use nts_core::hir::regexp::{CharacterSet, Matcher, Reach, STICKY, Step};
use nts_jvm_emitter::code::{Code, Error, Label};
use nts_jvm_emitter::{ClassBuilder, Compare, Kind, Pool, VType, access, insn};
use nts_semantic_schema::Origin;

use super::{SCRATCH, SET, load_fold, load_set};

const STRING: &str = "java/lang/String";
const CHARACTER: &str = "java/lang/Character";
const INPUT: u16 = 1;
const START: u16 = 2;
const AT: u16 = 3;
const LENGTH: u16 = 4;
const UNIT: u16 = 5;
const STATE: u16 = 6;
const RESUME: u16 = 7;

// Even with four inline ranges, a section stays within the 16-bit
// distance a conditional branch can cover.
const SECTION_STEPS: i32 = 192;
const SECTION_DESC: &str = "(Ljava/lang/String;IIIILnts/rt/NtsRegExpScratch;)J";
const CONTINUATION: u16 = 9;
const FAILED: i32 = -1;
const ACCEPTED: i32 = -2;

pub(super) fn emit(
    package: &str,
    origin: &Origin,
    class: &str,
    matchers: &Matchers<'_>,
    (id, matcher): (usize, &Matcher),
    pool: &mut Pool,
    builder: &mut ClassBuilder,
) -> Result<(), Error> {
    let locals = vec![
        VType::Object(class.to_owned()),
        VType::Object(STRING.to_owned()),
        VType::Integer,
    ];
    let search = if matcher.matches_nothing() {
        let mut code = Code::new(locals, 3);
        code.const_int(origin, pool, FAILED);
        code.ret(origin, Some(Kind::Int));
        code.finish(pool)?
    } else {
        let reach = matchers.reach(id);
        let mut search = Search::new(package, origin, matchers, matcher, reach, pool, locals);
        if reach.steps.len() <= SECTION_STEPS as usize {
            search.direct();
        } else {
            search.sectioned(class, builder)?;
        }
        search.code.finish(search.pool)?
    };
    builder.method(
        access::PUBLIC,
        "search",
        "(Ljava/lang/String;I)I",
        Some(search),
    );
    Ok(())
}

struct Search<'a, 'm> {
    code: Code,
    pool: &'a mut Pool,
    origin: &'a Origin,
    package: &'a str,
    matchers: &'a Matchers<'m>,
    matcher: &'m Matcher,
    reach: &'a Reach,
    steps: BTreeMap<usize, Label>,
    candidate: Label,
    failure: Label,
    miss: Label,
    exits: BTreeMap<usize, Label>,
    section: bool,
}

impl<'a, 'm> Search<'a, 'm> {
    fn new(
        package: &'a str,
        origin: &'a Origin,
        matchers: &'a Matchers<'m>,
        matcher: &'m Matcher,
        reach: &'a Reach,
        pool: &'a mut Pool,
        mut locals: Vec<VType>,
    ) -> Self {
        locals.extend([VType::Integer, VType::Integer, VType::Integer]);
        let sectioned = reach.steps.len() > SECTION_STEPS as usize;
        locals.push(
            if sectioned || matcher.state_slots > 0 || !reach.resumes.is_empty() {
                VType::Object(SCRATCH.to_owned())
            } else {
                VType::Top
            },
        );
        if sectioned || !reach.resumes.is_empty() {
            locals.push(VType::Long);
        }
        if sectioned {
            locals.push(VType::Integer);
        }
        let max_locals = locals.iter().map(VType::slots).sum();
        let mut code = Code::new(locals, max_locals);
        let candidate = code.label();
        let failure = code.label();
        let miss = code.label();
        Self {
            code,
            pool,
            origin,
            package,
            matchers,
            matcher,
            reach,
            steps: BTreeMap::new(),
            candidate,
            failure,
            miss,
            exits: BTreeMap::new(),
            section: false,
        }
    }

    fn direct(&mut self) {
        self.add_steps(self.reach.steps.iter().copied());
        self.candidates();
        self.advance(self.matcher.entry);
        self.emit_steps();
        if self.reach.fails {
            self.code.bind(self.failure);
            if !self.reach.resumes.is_empty() {
                self.dispatch_saved();
            }
            self.next_candidate();
        }
        self.miss();
    }

    /// Keep edges within each method as branches. A cross-method edge
    /// returns its continuation and UTF-16 position to the same search.
    fn sectioned(&mut self, class: &str, builder: &mut ClassBuilder) -> Result<(), Error> {
        let mut sections = BTreeMap::<i32, Vec<usize>>::new();
        for &step in &self.reach.steps {
            sections
                .entry(step_key(step) / SECTION_STEPS)
                .or_default()
                .push(step);
        }
        for (&number, steps) in &sections {
            let body = self.section_body(class, steps)?;
            builder.method(
                access::PRIVATE | access::SYNTHETIC,
                section_name(number),
                SECTION_DESC,
                Some(body),
            );
        }
        self.candidates();
        self.index(self.matcher.entry);
        self.store(CONTINUATION);
        let dispatch = self.code.label();
        self.code.bind(dispatch);
        self.dispatch_section(class, sections.keys().copied());
        self.unpack();
        self.store(CONTINUATION);
        self.load(CONTINUATION);
        self.branch_zero(Compare::Ge, dispatch);
        self.load(CONTINUATION);
        self.int(FAILED);
        self.branch_int(Compare::Eq, self.failure);
        self.load(AT);
        self.code.ret(self.origin, Some(Kind::Int));
        self.code.bind(self.failure);
        if !self.reach.resumes.is_empty() {
            self.pop_choice();
            self.store(CONTINUATION);
            self.load(CONTINUATION);
            self.branch_zero(Compare::Ge, dispatch);
        }
        self.next_candidate();
        self.miss();
        Ok(())
    }

    fn dispatch_section(&mut self, class: &str, section_numbers: impl Iterator<Item = i32>) {
        let cases: Vec<_> = section_numbers
            .map(|number| (number, self.code.label()))
            .collect();
        self.load(CONTINUATION);
        self.int(SECTION_STEPS);
        self.code.arithmetic(self.origin, insn::DIV, Kind::Int);
        self.code.lookup_switch(self.origin, self.miss, &cases);
        let complete = self.code.label();
        for (number, label) in cases {
            self.code.bind(label);
            self.code.load(self.origin, Kind::Ref, 0);
            self.input();
            self.load(CONTINUATION);
            self.load(AT);
            self.load(LENGTH);
            self.int(0);
            self.state();
            self.code.invoke_special(
                self.origin,
                self.pool,
                class,
                &section_name(number),
                SECTION_DESC,
            );
            self.code.store(self.origin, Kind::Long, RESUME);
            self.goto(complete);
        }
        self.code.bind(complete);
    }

    fn section_body(
        &mut self,
        class: &str,
        steps: &[usize],
    ) -> Result<nts_jvm_emitter::Body, Error> {
        let locals = vec![
            VType::Object(class.to_owned()),
            VType::Object(STRING.to_owned()),
            VType::Integer,
        ];
        let mut section = Search::new(
            self.package,
            self.origin,
            self.matchers,
            self.matcher,
            self.reach,
            self.pool,
            locals,
        );
        section.section = true;
        section.add_steps(steps.iter().copied());
        section.code.initialize_locals(section.origin, RESUME);
        section.load(START);
        let cases: Vec<_> = section
            .steps
            .iter()
            .map(|(&step, &label)| (step_key(step), label))
            .collect();
        section
            .code
            .lookup_switch(section.origin, section.failure, &cases);
        section.emit_steps();
        for (next, exit) in std::mem::take(&mut section.exits) {
            section.code.bind(exit);
            section.return_section(step_key(next));
        }
        section.code.bind(section.failure);
        section.long(-1);
        section.code.ret(section.origin, Some(Kind::Long));
        section.code.finish(section.pool)
    }

    fn return_section(&mut self, next: i32) {
        self.long(i64::from(next) << 32);
        self.load(AT);
        self.code
            .convert(self.origin, insn::I2L, Kind::Int, Kind::Long);
        self.code.bitwise(self.origin, insn::OR, Kind::Long);
        self.code.ret(self.origin, Some(Kind::Long));
    }

    fn add_steps(&mut self, steps: impl Iterator<Item = usize>) {
        self.steps
            .extend(steps.map(|index| (index, self.code.label())));
    }

    fn emit_steps(&mut self) {
        for (index, label) in self.steps.clone() {
            self.code.bind(label);
            self.step(&self.matcher.steps[index]);
        }
    }

    fn destination(&mut self, step: usize) -> Label {
        if let Some(&label) = self.steps.get(&step) {
            label
        } else {
            assert!(self.section, "a direct continuation must have a label");
            *self.exits.entry(step).or_insert_with(|| self.code.label())
        }
    }

    fn advance(&mut self, step: usize) {
        let label = self.destination(step);
        self.goto(label);
    }

    fn miss(&mut self) {
        self.code.bind(self.miss);
        self.int(FAILED);
        self.code.ret(self.origin, Some(Kind::Int));
    }

    fn sticky(&self) -> bool {
        self.matcher.flags & STICKY != 0
    }

    fn candidates(&mut self) {
        self.code.initialize_locals(self.origin, AT);
        self.input();
        self.virtual_call(STRING, "length", "()I");
        self.store(LENGTH);
        if self.matcher.unicode() {
            let at_boundary = self.code.label();
            self.splits_pair(START);
            self.branch_zero(Compare::Eq, at_boundary);
            self.move_index(START, -1);
            self.code.bind(at_boundary);
        }
        if let Some(set) = &self.matcher.required {
            self.find(set);
            self.branch_zero(Compare::Lt, self.miss);
        }
        if self.matcher.state_slots > 0 || !self.reach.resumes.is_empty() {
            self.code.new_object(self.origin, self.pool, SCRATCH);
            self.code.dup(self.origin);
            self.index(self.matcher.state_slots);
            self.code
                .invoke_special(self.origin, self.pool, SCRATCH, "<init>", "(I)V");
            self.code.store(self.origin, Kind::Ref, STATE);
        }
        self.code.bind(self.candidate);
        if let Some(set) = &self.matcher.first {
            self.first_candidate(set);
        } else {
            self.load(START);
            self.store(AT);
        }
    }

    fn first_candidate(&mut self, set: &CharacterSet) {
        self.find(set);
        self.store(AT);
        self.load(AT);
        self.branch_zero(Compare::Lt, self.miss);
        if self.sticky() {
            self.load(START);
            self.load(AT);
            self.branch_int(Compare::Ne, self.miss);
        } else if self.matcher.unicode() {
            // The prefilter finds code units. A trail in a pair cannot start a
            // match even if it is in the first set.
            let keep = self.code.label();
            self.load(START);
            self.load(AT);
            self.branch_int(Compare::Eq, keep);
            self.splits_pair(AT);
            self.branch_zero(Compare::Eq, keep);
            self.load(AT);
            self.int(1);
            self.add();
            self.store(START);
            self.goto(self.candidate);
            self.code.bind(keep);
        }
        self.load(AT);
        self.store(START);
    }

    fn finds_table(&mut self, id: usize) {
        load_set(&mut self.code, self.pool, self.origin, self.package, id);
    }

    fn find(&mut self, set: &CharacterSet) {
        self.finds_table(self.matchers.table(set));
        self.input();
        self.load(START);
        self.virtual_call(SET, "find", "(Ljava/lang/String;I)I");
    }

    fn splits_pair(&mut self, slot: u16) {
        self.input();
        self.load(slot);
        self.static_call(crate::types::REGEXP, "splitsPair", "(Ljava/lang/String;I)Z");
    }

    fn next_candidate(&mut self) {
        if self.sticky() {
            return;
        }
        self.load(START);
        self.load(LENGTH);
        self.branch_int(Compare::Ge, self.miss);
        if self.matcher.unicode() {
            self.input();
            self.load(START);
            self.virtual_call(STRING, "codePointAt", "(I)I");
            self.static_call(CHARACTER, "charCount", "(I)I");
            self.load(START);
            self.add();
            self.store(START);
        } else {
            self.move_index(START, 1);
        }
        self.goto(self.candidate);
    }

    fn pop_choice(&mut self) {
        self.state();
        self.virtual_call(SCRATCH, "backtrack", "()J");
        self.code.store(self.origin, Kind::Long, RESUME);
        self.unpack();
    }

    /// The low word is the UTF-16 position, the high word a continuation.
    fn unpack(&mut self) {
        self.code.load(self.origin, Kind::Long, RESUME);
        self.code
            .convert(self.origin, insn::L2I, Kind::Long, Kind::Int);
        self.store(AT);
        self.code.load(self.origin, Kind::Long, RESUME);
        self.int(32);
        self.code.shift(self.origin, insn::USHR, Kind::Long);
        self.code
            .convert(self.origin, insn::L2I, Kind::Long, Kind::Int);
    }

    fn dispatch_saved(&mut self) {
        self.pop_choice();
        if let Some(&next) = self.reach.resumes.first()
            && self.reach.resumes.len() == 1
        {
            self.index(next);
            self.branch_int(Compare::Eq, self.steps[&next]);
        } else {
            let exhausted = self.code.label();
            let cases: Vec<_> = self
                .reach
                .resumes
                .iter()
                .map(|&index| (step_key(index), self.steps[&index]))
                .collect();
            self.code.lookup_switch(self.origin, exhausted, &cases);
            self.code.bind(exhausted);
        }
    }

    fn step(&mut self, step: &Step) {
        match *step {
            Step::Accept => {
                if self.section {
                    self.return_section(ACCEPTED);
                } else {
                    self.load(AT);
                    self.code.ret(self.origin, Some(Kind::Int));
                }
            }
            Step::Consume { ref set, next } => self.consume(set, next),
            Step::Assert { end, next } => {
                self.load(AT);
                if end {
                    self.load(LENGTH);
                    self.branch_int(Compare::Ne, self.failure);
                } else {
                    self.branch_zero(Compare::Ne, self.failure);
                }
                self.advance(next);
            }
            Step::Choice { first, second } => {
                if !self.reach.resumes.is_empty() {
                    self.state();
                    self.index(second);
                    self.load(AT);
                    self.virtual_call(SCRATCH, "choice", "(II)V");
                }
                self.advance(first);
            }
            Step::Repeat { .. } | Step::BeginRepeat { .. } | Step::AdvanceRepeat { .. } => {
                self.repeat(step);
            }
            Step::Capture { .. } | Step::ClearCaptures { .. } | Step::Backreference { .. } => {
                self.capture(step);
            }
        }
    }

    fn consume(&mut self, set: &CharacterSet, next: usize) {
        if set.ranges().is_empty() {
            self.goto(self.failure);
            return;
        }
        self.load(AT);
        self.load(LENGTH);
        self.branch_int(Compare::Ge, self.failure);
        let decode = self.matcher.decodes(set);
        self.input();
        self.load(AT);
        if decode {
            self.virtual_call(STRING, "codePointAt", "(I)I");
        } else {
            self.virtual_call(STRING, "charAt", "(I)C");
        }
        self.store(UNIT);
        match self.matchers.membership(set) {
            Membership::Ranges(ranges) => self.ranges(ranges),
            Membership::Table(id) => {
                self.finds_table(id);
                self.load(UNIT);
                self.virtual_call(SET, "has", "(I)Z");
                self.branch_zero(Compare::Eq, self.failure);
            }
        }
        if decode {
            self.load(UNIT);
            self.static_call(CHARACTER, "charCount", "(I)I");
            self.load(AT);
            self.add();
            self.store(AT);
        } else {
            self.move_index(AT, 1);
        }
        self.advance(next);
    }

    fn ranges(&mut self, ranges: &[(u32, u32)]) {
        let Some((&(last_lo, last_hi), earlier)) = ranges.split_last() else {
            return;
        };
        let hit = self.code.label();
        for &(lo, hi) in earlier {
            self.lower_bound(lo);
            self.load(UNIT);
            self.index(hi as usize);
            self.branch_int(Compare::Lt, hit);
        }
        self.lower_bound(last_lo);
        self.load(UNIT);
        self.index(last_hi as usize);
        self.branch_int(Compare::Ge, self.failure);
        self.code.bind(hit);
    }

    fn lower_bound(&mut self, lo: u32) {
        if lo != 0 {
            self.load(UNIT);
            self.index(lo as usize);
            self.branch_int(Compare::Lt, self.failure);
        }
    }

    fn repeat(&mut self, step: &Step) {
        self.state();
        match *step {
            Step::BeginRepeat { slot, next } => {
                self.index(slot);
                self.virtual_call(SCRATCH, "beginRepeat", "(I)V");
                self.advance(next);
            }
            Step::Repeat {
                slot,
                min,
                max,
                greedy,
                body,
                next,
            } => {
                self.index(slot);
                self.load(AT);
                self.long(i64::from(min));
                self.long(max.map_or(i64::MAX, i64::from));
                self.index(body);
                self.index(next);
                self.int(i32::from(greedy));
                self.virtual_call(SCRATCH, "repeat", "(IIJJIIZ)I");
                self.index(body);
                let body = self.destination(body);
                self.branch_int(Compare::Eq, body);
                self.advance(next);
            }
            Step::AdvanceRepeat { slot, min, next } => {
                self.index(slot);
                self.load(AT);
                self.long(i64::from(min));
                self.virtual_call(SCRATCH, "advanceRepeat", "(IIJ)Z");
                self.branch_zero(Compare::Eq, self.failure);
                self.advance(next);
            }
            _ => unreachable!("a repetition step"),
        }
    }

    fn capture(&mut self, step: &Step) {
        self.state();
        match *step {
            Step::Capture { slot, start, next } => {
                self.index(slot);
                self.load(AT);
                self.int(i32::from(start));
                self.virtual_call(SCRATCH, "capture", "(IIZ)V");
                self.advance(next);
            }
            Step::ClearCaptures { ref slots, next } => {
                self.index(slots.start);
                self.index(slots.end);
                self.virtual_call(SCRATCH, "clearCaptures", "(II)V");
                self.advance(next);
            }
            Step::Backreference { slot, next } => {
                self.index(slot);
                self.input();
                self.load(AT);
                self.int(i32::from(self.matcher.unicode()));
                if let Some(table) = self.matchers.folding_for(self.matcher) {
                    load_fold(&mut self.code, self.pool, self.origin, self.package, table);
                    self.virtual_call(SCRATCH, "backreferenceFolded", "(ILjava/lang/String;IZ[I)I");
                } else {
                    self.virtual_call(SCRATCH, "backreference", "(ILjava/lang/String;IZ)I");
                }
                self.store(AT);
                self.load(AT);
                self.branch_zero(Compare::Lt, self.failure);
                self.advance(next);
            }
            _ => unreachable!("a capture step"),
        }
    }

    fn input(&mut self) {
        self.code.load(self.origin, Kind::Ref, INPUT);
    }

    fn state(&mut self) {
        self.code.load(self.origin, Kind::Ref, STATE);
    }

    fn load(&mut self, slot: u16) {
        self.code.load(self.origin, Kind::Int, slot);
    }

    fn store(&mut self, slot: u16) {
        self.code.store(self.origin, Kind::Int, slot);
    }

    fn int(&mut self, value: i32) {
        self.code.const_int(self.origin, self.pool, value);
    }

    fn index(&mut self, value: usize) {
        self.int(i32::try_from(value).expect("a matcher index fits an int"));
    }

    fn long(&mut self, value: i64) {
        self.code.const_long(self.origin, self.pool, value);
    }

    fn add(&mut self) {
        self.code.arithmetic(self.origin, insn::ADD, Kind::Int);
    }

    fn move_index(&mut self, slot: u16, by: i32) {
        self.load(slot);
        self.int(by);
        self.add();
        self.store(slot);
    }

    fn static_call(&mut self, owner: &str, member: &str, descriptor: &str) {
        self.code
            .invoke_static(self.origin, self.pool, owner, member, descriptor);
    }

    fn virtual_call(&mut self, owner: &str, member: &str, descriptor: &str) {
        self.code
            .invoke_virtual(self.origin, self.pool, owner, member, descriptor);
    }

    fn goto(&mut self, target: Label) {
        self.code.goto(self.origin, target);
    }

    fn branch_int(&mut self, compare: Compare, target: Label) {
        self.code.branch_int(self.origin, compare, target);
    }

    fn branch_zero(&mut self, compare: Compare, target: Label) {
        self.code.branch_zero(self.origin, compare, target);
    }
}

fn step_key(index: usize) -> i32 {
    i32::try_from(index).expect("a matcher step fits an int")
}

fn section_name(number: i32) -> String {
    format!("section{number}")
}
