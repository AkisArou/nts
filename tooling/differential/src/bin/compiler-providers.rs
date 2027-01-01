//! Write the compiler's manifest from its Rust capability table.
use anyhow::{Result, bail, ensure};
use nts_core::hir::features::{
    ProviderKind, compiler_intrinsic_provider, compiler_providers, compiler_realm,
};
use serde_json::{Value, json};

fn manifest() -> Value {
    let provides: serde_json::Map<_, _> = compiler_providers()
        .into_iter()
        .map(|row| {
            let key = match row.kind {
                ProviderKind::Compiler => "compiler",
                ProviderKind::Source => "source",
                ProviderKind::Binding => "binding",
            };
            (
                row.feature,
                json!({
                    (key): true,
                    "uses": row.uses,
                    "members": row.members,
                    "limits": row.limits,
                }),
            )
        })
        .collect();
    json!({"nts": {"provides": provides, "realm": realm()}})
}

fn realm() -> serde_json::Map<String, Value> {
    compiler_realm()
        .map(|object| {
            let mut row = json!(object);
            row["properties"] = json!(object.own_properties().collect::<Vec<_>>());
            row["provider"] = json!(object.function.and_then(|_| {
                let (global, member) = compiler_intrinsic_provider(object.id)?;
                Some(json!({"feature": format!("es:{global}"), "member": member}))
            }));
            (object.id.0.to_owned(), row)
        })
        .collect()
}

fn bytes() -> Result<String> {
    Ok(serde_json::to_string_pretty(&manifest())? + "\n")
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../compiler/core/providers/manifest.json");
    match args.as_slice() {
        [] => print!("{}", bytes()?),
        [flag] if flag == "--write" => std::fs::write(path, bytes()?)?,
        [flag] if flag == "--check" => ensure!(
            std::fs::read_to_string(path)? == bytes()?,
            "compiler provider manifest is stale; run cargo run -p nts-differential --bin compiler-providers -- --write"
        ),
        _ => bail!("usage: compiler-providers [--write | --check]"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn checked_in_manifest_is_exactly_the_rust_table() {
        assert_eq!(
            include_str!("../../../../compiler/core/providers/manifest.json"),
            bytes().expect("serialize compiler manifest")
        );
    }

    #[test]
    fn claims_are_partial_compiler_surfaces_not_helper_or_future_policy_names() {
        let value = manifest();
        let claims = value["nts"]["provides"]
            .as_object()
            .expect("provides is an object");
        assert_eq!(claims["es:JSON"]["members"], json!(["parse", "stringify"]));
        assert_eq!(claims["web:console"]["compiler"], true);
        assert!(claims.values().all(|claim| claim.get("kind").is_none()));
        assert!(!claims.contains_key("host:utf8"));
        assert!(!claims.contains_key("web:structuredClone"));
        assert!(!claims.contains_key("nts_console_write"));
        assert_eq!(claims["es:RegExp"]["uses"], json!([]));
        assert_eq!(
            claims["es:RegExp"]["members"],
            json!(["prototype.lastIndex", "prototype.test"])
        );
        assert_eq!(
            value,
            manifest(),
            "no path, clock, locale or iteration-order input"
        );
    }

    #[test]
    fn builtin_realm_matches_node() {
        let output = Command::new("node")
            .arg("-e")
            .arg(include_str!("compiler-realm-oracle.js"))
            .args([
                "Array",
                "Number",
                "Object.prototype.hasOwnProperty",
                "String",
                "parseFloat",
                "parseInt",
            ])
            .output()
            .expect("run Node to enumerate the covered builtin roots");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let expected = serde_json::from_slice::<Value>(&output.stdout).expect("Node realm JSON");
        let mut actual = realm();
        for object in actual.values_mut() {
            object
                .as_object_mut()
                .expect("manifest object")
                .remove("provider");
        }
        assert_eq!(json!(actual), expected);
    }

    #[test]
    fn construction_and_direct_provider_admission_are_independent() {
        let realm = realm();
        assert_eq!(realm["Number"]["function"]["constructible"], true);
        assert_eq!(
            realm["Number"]["provider"],
            json!({"feature": "es:Number", "member": null}),
        );
        assert_eq!(
            manifest()["nts"]["provides"]["es:Number"]["uses"],
            json!(["call"])
        );
        assert_eq!(
            realm["Number.prototype.toPrecision"]["provider"]["member"],
            "prototype.toPrecision",
        );
        assert!(realm["Number.prototype.valueOf"]["provider"].is_null());
    }
}
