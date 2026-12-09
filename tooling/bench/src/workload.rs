mod tests {
    use crate::repo_input;
    use crate::{
        capture_snapshot,
        workload::{Answer, Workload},
    };
    use anyhow::{Context, Result};
    use camino::{Utf8Path, Utf8PathBuf};
    use nts_core::hir;

    const SOURCES: &[(&str, &str)] = &[
        (
            "returned-serialization",
            "export function work(n: number): number { return n; } export const seed = 3;",
        ),
        (
            "promised-serialization",
            "export async function work(n: number): Promise<number> { return n; } export const seed = 3;",
        ),
        (
            "render-first",
            "export function render(n: number): string { return `result ${n}`; }\nexport function\nwork(n: number): number { return n + 1; }\nexport const seed: number = (13 as 12);",
        ),
        (
            "legacy",
            "export function scan(n: number): number { return n; } export const seed = 3;",
        ),
        (
            "negative-zero",
            "export function work(n: number): number { return 1 / n; } export const seed = -(0);",
        ),
        (
            "missing",
            "export function work(n: number): number { return n; }",
        ),
        (
            "ambiguous",
            "export function f(n: number): number { return n; } export function g(n: number): number { return n; } export const seed = 1;",
        ),
        (
            "wrong-work",
            "export function work(n: number): string { return `${n}`; } export function f(n: number): number { return n; } export const seed = 1;",
        ),
        (
            "mutable",
            "export function work(n: number): number { return n; } export let seed = 1;",
        ),
        (
            "computed",
            "export function work(n: number): number { return n; } export const seed = Math.random();",
        ),
        (
            "custom",
            "export function scale(values: number[]): number { return values.length; }",
        ),
        (
            "closure",
            "export const work = (n: number): number => n; export const seed = 1;",
        ),
        (
            "overload",
            "export function work(n: number): number; export function work(n: string): number; export function work(n: number | string): number { return Number(n); } export const seed = 1;",
        ),
        (
            "alias",
            "function different(n: number): number { return n; } export { different as work }; export const seed = 1;",
        ),
        (
            "promised",
            "export async function work(n: number): Promise<number> { return n + 1; } export const seed = 13;",
        ),
        (
            "promised-inferred",
            "export async function work(n: number) { return n * 2; } export const seed = 2;",
        ),
        (
            "promised-text",
            "export async function work(n: number): Promise<string> { return `${n}`; } export const seed = 1;",
        ),
        (
            "promised-own",
            "class Promise<T> { constructor(readonly value: T) {} } export function work(n: number): Promise<number> { return new Promise(n); } export const seed = 1;",
        ),
    ];

    /// The producer's serialization, which `workload-identity.ts` encodes.
    const SERIALIZATION: &str = include_str!("../workload-serialization.json");

    /// Every answer, exhaustively: a new variant fails to compile here, and
    /// once listed it changes the serialization the identity contract pins.
    fn every_answer() -> [Answer; 2] {
        let answers = [Answer::Returned, Answer::Promised];
        for answer in answers {
            match answer {
                Answer::Returned | Answer::Promised => {}
            }
        }
        answers
    }

    #[test]
    fn producer_serialization_is_the_identity_contract() -> Result<()> {
        let contract: serde_json::Value = serde_json::from_str(SERIALIZATION)?;
        let (root, snapshot) = source_controls()?;
        let mut produced = serde_json::Map::new();
        produced.insert(
            "whole-program".into(),
            serde_json::to_value(Workload::whole_program())?,
        );
        for answer in every_answer() {
            let name = match answer {
                Answer::Returned => "returned-serialization",
                Answer::Promised => "promised-serialization",
            };
            let workload =
                Workload::from_source(&snapshot, &root.join("cases").join(name).join("case.ts"))?;
            assert_eq!(workload.numeric()?.answer, answer);
            produced.insert(format!("{answer:?}"), serde_json::to_value(&workload)?);
        }
        assert_eq!(
            contract["produced"],
            serde_json::Value::Object(produced),
            "the Workload serialization changed: update tooling/bench/workload-serialization.json \
             and decide the new form's identity in tooling/bench/workload-identity.ts"
        );
        // Workloads recorded before a defaulted field existed still read as their form.
        for (name, legacy) in contract["legacy"]
            .as_object()
            .context("legacy serializations")?
        {
            let read: Workload = serde_json::from_value(legacy["serialized"].clone())?;
            let form = legacy["reads-as"].as_str().context("legacy form")?;
            assert_eq!(
                serde_json::to_value(&read)?,
                contract["produced"][form],
                "{name}"
            );
        }
        Ok(())
    }

    fn source_controls() -> Result<(
        crate::scratch::ScratchDir,
        nts_semantic_schema::SemanticSnapshot,
    )> {
        let fixtures_config = repo_input::file("tsconfig.fixtures.json");
        let root = crate::scratch::ScratchDir::in_target("bench-workload-controls");
        let cases = root.join("cases");
        for (name, source) in SOURCES.iter().copied() {
            let dir = cases.join(name);
            std::fs::create_dir_all(&dir)?;
            std::fs::write(dir.join("case.ts"), source)?;
        }
        for driver in ["driver.cpp", "driver.java", "driver.mjs"] {
            std::fs::write(cases.join("custom").join(driver), "")?;
        }
        let config = root.join("tsconfig.json");
        std::fs::write(
            &config,
            serde_json::to_vec(&serde_json::json!({
                "extends": fixtures_config, "include": ["cases/**/*.ts"]
            }))?,
        )?;
        let snapshot = capture_snapshot(&config)?;
        Ok((root, snapshot))
    }

    #[test]
    fn source_contract_and_driver_controls() -> Result<()> {
        let (root, snapshot) = source_controls()?;
        let cases = root.join("cases");
        let output = root.join("generated");
        std::fs::create_dir_all(&output)?;
        let plan = |name: &str| Workload::from_source(&snapshot, &cases.join(name).join("case.ts"));
        let selected = plan("render-first")?;
        assert_eq!(selected.numeric()?.callee, "work");
        assert_eq!(selected.numeric()?.input().parse::<f64>()?, 13.0);
        let recorded: Workload = serde_json::from_str(&serde_json::to_string(&selected)?)?;
        assert_eq!(recorded.numeric()?.callee, "work");
        assert_eq!(recorded.numeric()?.input().parse::<f64>()?, 13.0);
        assert_eq!(selected.roots, ["work", hir::lower::MODULE_INIT]);
        assert_eq!(selected.numeric()?.answer, Answer::Returned);
        assert_eq!(recorded.numeric()?.answer, Answer::Returned);
        assert_eq!(plan("legacy")?.numeric()?.callee, "scan");
        for name in ["promised", "promised-inferred"] {
            let promised = plan(name)?;
            assert_eq!(promised.numeric()?.answer, Answer::Promised, "{name}");
            let recorded: Workload = serde_json::from_str(&serde_json::to_string(&promised)?)?;
            assert_eq!(recorded.numeric()?.answer, Answer::Promised, "{name}");
        }
        assert_eq!(
            plan("negative-zero")?
                .numeric()?
                .input()
                .parse::<f64>()?
                .to_bits(),
            (-0.0_f64).to_bits()
        );
        for (name, reason) in [
            ("missing", "missing exported const seed"),
            ("ambiguous", "ambiguous numeric benchmark"),
            ("wrong-work", "contract (number) => number"),
            ("mutable", "seed must be const"),
            ("computed", "static numeric literal"),
            ("closure", "one direct function declaration"),
            ("overload", "one direct function declaration"),
            ("alias", "name its local implementation"),
            ("promised-text", "(number) => Promise<number>"),
            ("promised-own", "(number) => Promise<number>"),
        ] {
            let error = plan(name).err().context("invalid contract was accepted")?;
            assert!(format!("{error:#}").contains(reason), "{name}: {error:#}");
        }
        let custom = plan("custom")?;
        assert!(custom.numeric().is_err());
        assert_eq!(custom.roots, ["scale", hir::lower::MODULE_INIT]);

        exercise_drivers(&root, &cases.join("render-first"), &output, &selected)?;
        exercise_promised_drivers(&cases.join("promised"), &output, &plan("promised")?)?;
        Ok(())
    }
    fn exercise_drivers(
        root: &Utf8Path,
        case: &Utf8Path,
        output: &Utf8Path,
        selected: &Workload,
    ) -> Result<()> {
        let common = root.join("common");
        std::fs::create_dir_all(&common)?;
        // A completion-only test observer; no timing or calibration in a test.
        std::fs::write(
            common.join("bench.mjs"),
            "let reads = 0;\n\
             export function opaqueInput(value) { reads++; return value; }\n\
             export function measure(run) {\n\
               const answer = run();\n\
               if (reads !== 1) throw new Error('driver did not read its opaque input');\n\
               console.log(answer);\n\
             }\n",
        )?;
        let harness = crate::node_harness(case, output, "selected", selected)?;
        let invoke = |argument: Option<&str>| -> Result<std::process::Output> {
            let mut command = std::process::Command::new("node");
            command.arg(&harness);
            if let Some(argument) = argument {
                command.arg(argument);
            }
            Ok(command.output()?)
        };
        let result = invoke(Some(&selected.numeric()?.input()))?;
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&result.stdout).trim(), "14");
        let missing = invoke(None)?;
        assert!(!missing.status.success());
        assert!(String::from_utf8_lossy(&missing.stderr).contains("benchmark input missing"));
        let invalid = invoke(Some("not-a-number"))?;
        assert!(!invalid.status.success());
        assert!(String::from_utf8_lossy(&invalid.stderr).contains("not a finite number"));
        let native: Utf8PathBuf = crate::native_driver(case, output, "selected", false, selected)?;
        let driver = std::fs::read_to_string(native)?;
        assert!(driver.contains("double work(double);"));
        assert!(driver.contains("volatile double in0 = 1.3e1;"));
        assert!(!driver.contains("render("));
        assert!(!driver.contains("nts_bench_settle"));
        Ok(())
    }

    /// A promised workload's drivers wait for its promise: node's awaits it
    /// through `measureAsync`, the native one joins it on the libuv host.
    fn exercise_promised_drivers(
        case: &Utf8Path,
        output: &Utf8Path,
        promised: &Workload,
    ) -> Result<()> {
        // The shared observer `exercise_drivers` wrote, given an async form.
        let common = case
            .parent()
            .and_then(Utf8Path::parent)
            .context("benchmark case has no fixture root")?
            .join("common/bench.mjs");
        std::fs::write(
            &common,
            "export function opaqueInput(value) { return value; }\n\
             export function measure() { throw new Error('a promised workload took the synchronous timer'); }\n\
             export async function measureAsync(run) {\n\
               const pending = run();\n\
               if (!(pending instanceof Promise)) throw new Error('the workload did not answer with a promise');\n\
               console.log(await pending);\n\
             }\n",
        )?;
        let harness = crate::node_harness(case, output, "promised", promised)?;
        let result = std::process::Command::new("node")
            .arg(&harness)
            .arg(promised.numeric()?.input())
            .output()?;
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&result.stdout).trim(), "14");
        let native = crate::native_driver(case, output, "promised", false, promised)?;
        let driver = std::fs::read_to_string(native)?;
        assert!(driver.contains("NtsPromise *work(double);"), "{driver}");
        assert!(driver.contains("nts_bench_host_start();"), "{driver}");
        assert!(
            driver.contains("return nts_bench_settle(work(in0));"),
            "{driver}"
        );
        Ok(())
    }
}
