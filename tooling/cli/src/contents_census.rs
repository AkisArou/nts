//! Observation of production content proofs, not a typed-storage selector.

use anyhow::{Result, bail};
use nts_core::hir::contents::{CollectionSlot, Tags, Unknown, ValueFact};
use nts_core::hir::memory::{ContentsAllocation, ContentsWriter, SolveRevision};
use nts_core::hir::{self, Callee, OpKind};
use serde_json::{Value, json};

pub(super) fn command(config: &super::CompilationProject) -> Result<()> {
    if !super::rc_requested() {
        bail!("contents-census requires --rc: content cleanup uses the RC preparation");
    }
    let mut frontend = super::frontend_for(config)?;
    let snapshot = super::capture_project(&mut frontend, config)?;
    super::emission::snapshot_diagnostics(&snapshot, &mut super::emission::Report::live())?;
    let (preparation, prepared, invalid) = super::prepare_as(
        super::hir_preparation()?,
        config,
        &snapshot,
        super::ListingObservation::Contents,
    )?;
    if let Some(invalid) = invalid {
        bail!("the prepared program does not verify:\n{invalid}");
    }
    println!("{}", report(&prepared, &preparation));
    Ok(())
}

fn report(prepared: &hir::Prepared, preparation: &str) -> Value {
    let rows: Vec<_> = prepared
        .contents
        .allocations
        .iter()
        .map(|row| allocation(&prepared.program, row))
        .collect();
    let solves: Vec<_> = prepared
        .memory_solves
        .iter()
        .map(|solve| {
            let revision = match solve.revision {
                SolveRevision::BeforeFramePlacement => "before frame placement",
                SolveRevision::BeforeCounting => "before counting",
            };
            json!({"revision": revision, "work": solve.work})
        })
        .collect();
    json!({
        "schema": 2,
        "state": "PASS",
        "preparation": preparation,
        "unit": "prepared allocation identities, including named clones",
        "scope": "key and value payload eligibility from all known writers",
        "functions": prepared.program.funcs.len(),
        "pruned_functions": prepared.pruned,
        "uncompiled_functions": prepared.program.uncompiled.len(),
        "diagnostics": prepared.diagnostics.iter().map(|d| format!("{d:?}")).collect::<Vec<_>>(),
        "memory_solves": solves,
        "contents_and_cleanup_budget_exhaustions": prepared.contents.budget_exhaustions,
        "proof_failure": prepared.contents.failure.map(Unknown::reason),
        "rows": rows,
    })
}

fn writer(program: &hir::Program, writer: &ContentsWriter) -> Value {
    let func = &program.funcs[writer.function];
    json!({
        "function": func.name,
        "operation": writer.operation.0,
        "origin": format!("{:?}", func.value(writer.operation).origin),
        "fact": fact_json(writer.fact),
    })
}

fn allocation(program: &hir::Program, row: &ContentsAllocation) -> Value {
    let func = &program.funcs[row.function];
    let op = func.value(row.value);
    let OpKind::Call {
        callee: Callee::External(constructor),
        ..
    } = &op.kind
    else {
        unreachable!("collection allocation proof must name a constructor");
    };
    let (value, reason) = eligibility(row.value_slot);
    let (key, key_reason) = eligibility(row.key);
    json!({
        "function": func.name, "function_index": row.function, "value": row.value.0,
        // A raw layout's constructor is the census's tagged one: the census
        // reads the proof, which the layout consumed, not the layout.
        "constructor": match constructor.as_str() {
            "nts_map_new_f64" => "nts_map_new",
            "nts_set_new_f64" => "nts_set_new",
            other => other,
        },
        "origin": format!("{:?}", op.origin),
        "value_eligibility": value, "reason": reason, "fact": fact_json(row.value_slot),
        "key_eligibility": key, "key_reason": key_reason, "key_fact": fact_json(row.key),
        "open_route": row.open_route,
        "key_writers": row.writers(CollectionSlot::Key).iter().map(|w| writer(program, w)).collect::<Vec<_>>(),
        "value_writers": row.writers(CollectionSlot::Value).iter().map(|w| writer(program, w)).collect::<Vec<_>>(),
    })
}

fn eligibility(fact: ValueFact) -> (&'static str, &'static str) {
    let ValueFact::Known { tags, numbers } = fact else {
        let ValueFact::Unknown(reason) = fact else {
            unreachable!()
        };
        return ("Dynamic", reason.reason());
    };
    let optional = tags.contains(Tags::UNDEFINED);
    if tags == Tags::STRING || tags == Tags::STRING.union(Tags::UNDEFINED) {
        return (
            if optional {
                "Optional<String>"
            } else {
                "String"
            },
            "closed string payload",
        );
    }
    if tags == Tags::NUMBER || tags == Tags::NUMBER.union(Tags::UNDEFINED) {
        // Values preserve observable -0. A truncating accumulator's looser
        // zero policy cannot license an int32 storage column.
        let int32 = numbers.integral()
            && !numbers.maybe_negative_zero
            && numbers.lo >= f64::from(i32::MIN)
            && numbers.hi <= f64::from(i32::MAX);
        return (
            match (int32, optional) {
                (true, false) => "I32",
                (true, true) => "Optional<I32>",
                (false, false) => "F64",
                (false, true) => "Optional<F64>",
            },
            "closed numeric payload",
        );
    }
    if tags == Tags::BOOLEAN || tags == Tags::BOOLEAN.union(Tags::UNDEFINED) {
        return (
            if optional { "Optional<Bool>" } else { "Bool" },
            "closed boolean payload",
        );
    }
    if tags == Tags::NULL {
        return ("Unit<null>", "closed singleton payload");
    }
    if tags == Tags::UNDEFINED {
        return ("Unit<undefined>", "closed singleton payload");
    }
    if tags == Tags::NUMBER.without(Tags::NUMBER) {
        return ("Empty", "no stored payload");
    }
    if tags.intersects(Tags::REFERENCE)
        && !tags.contains(Tags::NUMBER)
        && !tags.contains(Tags::BOOLEAN)
    {
        return ("Dynamic", "precise managed payload layout unprovided");
    }
    ("Dynamic", "heterogeneous possible payload tags")
}

fn fact_json(fact: ValueFact) -> Value {
    match fact {
        ValueFact::Unknown(reason) => json!({"unknown": reason.reason()}),
        ValueFact::Known { tags, numbers } => {
            let names: Vec<_> = tags.names().collect();
            // String endpoints retain infinities rather than serializing them
            // as JSON null. Numeric facts never stand apart from possible tags.
            json!({"tags": names, "numbers": {"lo": numbers.lo.to_string(), "hi": numbers.hi.to_string(),
                "whole": numbers.whole, "maybe_nan": numbers.maybe_nan, "maybe_negative_zero": numbers.maybe_negative_zero}})
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nts_core::hir::contents::Unknown;
    use nts_core::hir::facts::Facts;

    #[test]
    fn value_storage_requires_all_tags_and_preserves_negative_zero() {
        let numbers = Facts {
            lo: -3.0,
            hi: 7.0,
            whole: true,
            maybe_nan: false,
            maybe_negative_zero: false,
        };
        let known = |tags, numbers| ValueFact::Known { tags, numbers };
        assert_eq!(eligibility(known(Tags::STRING, Facts::BOTTOM)).0, "String");
        assert_eq!(
            eligibility(known(Tags::STRING.union(Tags::UNDEFINED), Facts::BOTTOM)).0,
            "Optional<String>"
        );
        assert_eq!(
            eligibility(known(Tags::REFERENCE, Facts::BOTTOM)).0,
            "Dynamic"
        );
        assert_eq!(eligibility(known(Tags::NUMBER, numbers)).0, "I32");
        assert_eq!(
            eligibility(known(Tags::NUMBER.union(Tags::UNDEFINED), numbers)).0,
            "Optional<I32>"
        );
        assert_eq!(
            eligibility(known(Tags::BOOLEAN.union(Tags::UNDEFINED), Facts::BOTTOM)).0,
            "Optional<Bool>"
        );
        assert_eq!(
            eligibility(known(
                Tags::NUMBER,
                Facts {
                    maybe_negative_zero: true,
                    ..numbers
                }
            ))
            .0,
            "F64"
        );
        assert_eq!(
            eligibility(known(Tags::NUMBER.union(Tags::MANAGED), numbers)).0,
            "Dynamic"
        );
        assert_eq!(
            eligibility(ValueFact::Unknown(Unknown::Budget)),
            ("Dynamic", Unknown::Budget.reason())
        );
        assert_eq!(
            fact_json(ValueFact::Unknown(Unknown::OpenWriterSet))["unknown"],
            Unknown::OpenWriterSet.reason()
        );
    }
}
