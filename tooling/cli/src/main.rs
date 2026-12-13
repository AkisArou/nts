//! The `nts` command-line interface.
//!
//! Commands are added as the capability behind them becomes real. A command that
//! prints a plausible result for something the compiler cannot yet do is worse
//! than no command: unsupported reachable behavior has to be diagnosed
//! precisely, and that promise starts here.

mod apple_surface;
mod arguments;
mod bind;
mod bind_gir;
mod bind_header;
mod bind_objc;
mod bind_scratch;
mod bind_winmd;
mod build_manifest;
mod checkers;
mod contents_census;
mod emission;
mod expect_ir;
#[cfg(test)]
mod generator_inputs;
mod gir_surface;
mod jar_resources;
mod multi_emit;
mod native_paths;
mod node_dependencies;
mod objc_bindings;
mod objc_imports;
mod providers;
mod swift;
mod windows_surface;
mod xcframework;

use std::fmt::Write as _;

use anyhow::{Context, Result, anyhow, bail, ensure};
use camino::{Utf8Path, Utf8PathBuf};
use emission::{Input as EmissionInput, Report as EmissionReport};
use nts_core::hir::facts;
use nts_core::hir::{self, ArrayFill, BinOp, HirType, ManagedType, OpKind};
use nts_core::reachability;
use nts_diagnostics::SourceLocations;
use nts_frontend_ts::Frontend;
use nts_semantic_schema::SCHEMA_VERSION;

/// The tsconfig a command was pointed at, *and* its dependencies acquired.
///
/// Every command that builds a program goes through here, which is what makes
/// acquisition part of the build rather than a step somebody has to know
/// about: `pnpm install` and then compile, with no third command. When a
/// project has dependencies whose TypeScript could be recovered, the config
/// returned is the generated one that resolves them; otherwise it is the
/// developer's own, untouched.
///
/// `--no-acquire` opts out.
fn project(rest: &[String]) -> Result<Utf8PathBuf> {
    project_to(rest, &mut EmissionReport::live())
}

fn project_to(rest: &[String], report: &mut EmissionReport) -> Result<Utf8PathBuf> {
    let named = named_project(rest)?;
    // `--no-acquire` for a single run; `NTS_NO_ACQUIRE=1` for a whole shell.
    // The environment switch exists because this changes what *every* command
    // compiles, and five sessions share this checkout: somebody who finds a
    // lane red needs a way to take this out of the picture in one variable
    // rather than by editing arguments in a script they did not write.
    if rest.iter().any(|arg| arg == "--no-acquire")
        || std::env::var("NTS_NO_ACQUIRE").is_ok_and(|value| value != "0")
    {
        return Ok(named);
    }
    acquire_to(&named, report)
}

/// Acquire what this project's dependencies can supply, and return the config
/// to compile with.
///
/// A project with no `package.json` has no dependencies to acquire and is left
/// exactly as it was found -- which is every example in this repository but
/// one, so the common case costs a `stat`.
fn acquire_to(tsconfig: &Utf8Path, report: &mut EmissionReport) -> Result<Utf8PathBuf> {
    let dir = tsconfig
        .parent()
        .filter(|parent| !parent.as_str().is_empty())
        .map_or_else(|| Utf8PathBuf::from("."), Utf8Path::to_path_buf);
    if !dir.join("package.json").is_file() {
        return Ok(tsconfig.to_owned());
    }
    let acquisition = nts_deps::acquire(
        &dir,
        tsconfig,
        &nts_deps::Options {
            // The checker resolves the program this compiler compiles, so it is
            // the authority on which specifier means which file. Without it,
            // acquisition falls back to reading manifests and says so.
            checker_count: checkers::from_process()?,
            ..nts_deps::Options::default()
        },
    )?;

    // Quiet when everything worked, and specific when it did not. There is no
    // JavaScript fallback, so a dependency this compiler cannot take has to be
    // visible here rather than as a puzzling refusal inside a file nobody chose
    // to open.
    let refused: Vec<_> = acquisition
        .packages
        .iter()
        .filter(|package| !package.acquired())
        .collect();
    if !refused.is_empty() {
        report.err(format_args!(
            "{} of {} dependencies acquired; these have no TypeScript to compile:",
            acquisition.acquired(),
            acquisition.packages.len()
        ));
        for package in refused {
            report.err(format_args!(
                "  {} {} -- {}",
                package.name,
                package.version,
                package.route.describe()
            ));
        }
        // The lowerer names the *kind* of failure — "an imported name whose
        // implementation is not in this program" — and this names the package
        // it came from, which the lowerer cannot: a module specifier's text is
        // not in the snapshot. Two halves of one sentence, printed by the two
        // layers that each hold half.
        report.err(format_args!(
            "  a name imported from one of these will refuse below."
        ));
    }
    Ok(acquisition.tsconfig.unwrap_or_else(|| tsconfig.to_owned()))
}

/// The tsconfig a command was pointed at.
///
/// Returns an error rather than a path so that naming something that is not a
/// project fails here instead of downstream as an empty program -- which is
/// indistinguishable from a program that legitimately has nothing in it.
/// The program a project directory describes.
///
/// **`Config.tsconfig` is what a config says its program is, and nothing read
/// it.** Its own documentation calls it "the program's source of truth ...
/// optional, defaulting to `./tsconfig.json` beside this file ... named only
/// when it differs" -- and a config naming `./program.json` was ignored, the
/// build failing on a `tsconfig.json` its author had deliberately not written.
/// A field that parses and does nothing.
///
/// **Naming the config means naming the project it describes.** A directory
/// already resolved to the `tsconfig.json` in it, and `nts build
/// path/to/nts.config.ts` is the same request spelled the other obvious way --
/// it is the file a person has open. Taken literally it made the *config* the
/// program, and `tests/programs/library` failed with four `TS5097 An import path can
/// only end with a '.ts' extension`, about `@nts/config`'s own `package.json`.
/// Nothing in the tree built that example, so it had no observer.
///
/// **A config that will not evaluate falls through to the default rather than
/// reporting here.** `build` resolves it again a moment later and says why with
/// context this has no room for, and two messages for one fault is worse than a
/// late one. `resolve` is memoised per process, so asking twice costs one
/// `node`.
fn program_of(dir: &Utf8Path) -> Utf8PathBuf {
    let default = dir.join("tsconfig.json");
    let config = dir.join(nts_build::config::FILE_NAME);
    if !config.is_file() {
        return default;
    }
    nts_build::config::resolve(&config)
        .ok()
        .and_then(|resolved| resolved.tsconfig)
        .map_or(default, |named| dir.join(named))
}

fn named_project(rest: &[String]) -> Result<Utf8PathBuf> {
    let mut skip_next = false;
    let mut found = None;
    for arg in rest {
        if skip_next {
            skip_next = false;
            continue;
        }
        if arguments::takes_value(arg) {
            skip_next = true;
            continue;
        }
        if !arg.starts_with("--") {
            found = Some(Utf8PathBuf::from(arg));
            break;
        }
    }
    let named_one = found.is_some();
    let path = found.unwrap_or_else(|| Utf8PathBuf::from("tsconfig.json"));
    // A directory and the config file are the same request -- "the project
    // here" -- and both have to ask the config which program it describes. An
    // explicitly named file is the caller being specific, and wins outright.
    let here = if path.is_dir() {
        Some(path.clone())
    } else if path.file_name() == Some(nts_build::config::FILE_NAME) {
        Some(
            path.parent()
                .filter(|parent| !parent.as_str().is_empty())
                .map_or_else(|| Utf8PathBuf::from("."), Utf8Path::to_path_buf),
        )
    } else {
        None
    };
    let path = here.map_or(path, |dir| program_of(&dir));
    if !path.is_file() {
        // **Missing and wrong-shaped are different mistakes**, and one message
        // for both sends a person to check a file's contents when the file is
        // not there. `nts build` in a directory without one answered
        // "`tsconfig.json` is not a tsconfig", which reads as a complaint about
        // a file they can see.
        if path.exists() {
            bail!("`{path}` is not a file: name the project's tsconfig.json");
        }
        if !named_one {
            bail!(
                "no `tsconfig.json` here. Run this in a project directory, or name \
                 the tsconfig: `nts <command> path/to/tsconfig.json`"
            );
        }
        bail!("`{path}` does not exist: name the project's tsconfig.json");
    }
    Ok(path)
}

/// `nts check`: run a compiled program and node side by side.
fn check(rest: &[String]) -> Result<()> {
    let measured = (|| {
        let tsconfig = project(rest)?;
        let mut source = frontend_for(&tsconfig)?;
        let oracle = arguments::value_of(rest, "--oracle-prepared").map(Utf8Path::new);
        nts_differential::check_with_oracle(&tsconfig, &mut source, oracle)
    })();
    if rest.iter().any(|argument| argument == "--json") {
        return print_check_json(measured);
    }
    print_check_text(&measured?)
}

/// A pending source: nothing was compared with node, and what its compiled
/// run decided alone, which no record can change.
fn print_pending(
    report: &nts_differential::Report,
    pending: &nts_differential::check_report::Pending,
) {
    // Not a failure: the full check records the population after landing.
    println!(
        "pending: {} is not recorded in {} yet, so nothing was compared; \
         to compare it now, record it: {}",
        pending.source, pending.record, pending.command
    );
    // What the compiled run decided alone, which no record can change.
    if report.functions > 0 {
        println!(
            "compiled run before its record: {} runtime declines, {} calls without \
             compiled bindings, {} timed out, {} aborted, of {} cases",
            report.refused.saturating_sub(report.unavailable),
            report.unavailable,
            report.timeouts,
            report.aborts.len(),
            report.expected
        );
    }
    for abort in report.aborts.iter().take(5) {
        println!("  the compiled program aborted: {abort}");
    }
}

/// The report a person reads: what was compared, and what was not.
fn print_check_text(report: &nts_differential::Report) -> Result<()> {
    if let Some(pending) = &report.pending {
        print_pending(report, pending);
        return Ok(());
    }
    if report.programs == 1 {
        return print_whole_program(report);
    }
    if report.functions == 0 {
        println!(
            "nothing to check: no exported function has scalar arguments \
             and a scalar result"
        );
        return Ok(());
    }
    if report.status() == nts_differential::check_report::Status::AllUnavailable {
        println!(
            "{} of {} cases declined; no compiled cases compared",
            report.unavailable, report.expected
        );
        return Ok(());
    }
    if report.unavailable > 0 {
        println!(
            "{} case(s) have no available compiled binding",
            report.unavailable
        );
    }
    let runtime_declined = report.refused.saturating_sub(report.unavailable);
    if runtime_declined > 0 {
        println!("{runtime_declined} case(s) the compiled program declined at run time");
    }
    if report.timeouts > 0 {
        // Its own line, above the count, because for a long time it had no
        // line and arrived inside the one above: a case that ran out of time
        // was reported as the program *declining* its input. See
        // `stopped_with` for the run that found it.
        println!(
            "TIMED OUT: {} case(s) did not finish; no comparison was made for them",
            report.timeouts
        );
    }
    if report.checked < report.expected {
        println!(
            "checked {} of {} cases; the rest were not compared",
            report.checked, report.expected
        );
    } else {
        println!(
            "checked {} cases across {} function(s)",
            report.checked, report.functions
        );
    }
    if report.approximated > 0 {
        println!(
            "{} case(s) matched only to within {} ULP, in functions whose \
             result the specification leaves implementation-approximated \
             -- glibc and V8 are both right there",
            report.approximated,
            nts_differential::TOLERANCE
        );
    }
    for abort in report.aborts.iter().take(5) {
        println!("  the compiled program aborted: {abort}");
    }
    for (native, engine) in report.disagreements.iter().take(20) {
        println!("  nts  {native}");
        println!("  node {engine}");
    }
    if report.agreed() {
        // Every case *compared* agreed. When some were declined, timed out or
        // never reached, that is fewer than the cases there were, and the
        // summary says so on this line rather than only in the lines above:
        // a JVM review read "agreed on every case" over 32 of 87 and took
        // the backend for at parity.
        if report.checked < report.expected || report.refused > 0 || report.timeouts > 0 {
            println!(
                "agreed on every case it compared: {} of {}",
                report.checked, report.expected
            );
        } else {
            println!("agreed on every case");
        }
        return Ok(());
    }
    if !report.aborts.is_empty() {
        bail!(
            "the compiled program aborted {} time(s) for a reason that is \
             not the program correctly declining its input",
            report.aborts.len()
        )
    }
    if report.checked == 0 {
        bail!(
            "no compiled cases compared: {runtime_declined} runtime declines, {} \
             unavailable bindings and {} timed out of {} generated cases",
            report.unavailable,
            report.timeouts,
            report.expected
        )
    }
    bail!(
        "{} case(s) disagree between the compiled program and node",
        report.disagreements.len()
    )
}

fn print_check_json(measured: Result<nts_differential::Report>) -> Result<()> {
    match measured {
        Ok(report) => {
            println!("{}", report.json());
            if report.status().succeeds() {
                Ok(())
            } else {
                bail!("check disposition: {:?}", report.status())
            }
        }
        Err(error) => {
            println!("{}", nts_differential::check_report::error_json(&error));
            Err(error)
        }
    }
}

/// A program with no case to call, compared whole: its stdout and its exit
/// status, each run once.
fn print_whole_program(report: &nts_differential::Report) -> Result<()> {
    for abort in &report.aborts {
        println!("  the compiled program aborted: {abort}");
    }
    for (native, engine) in report.disagreements.iter().take(20) {
        println!("  nts  {native}");
        println!("  node {engine}");
    }
    if report.agreed() {
        println!("compared the whole program: the same stdout and exit status as node");
        return Ok(());
    }
    if report.timeouts > 0 {
        bail!("TIMED OUT: the whole program did not finish; nothing was compared")
    }
    if !report.aborts.is_empty() {
        bail!("the compiled program aborted, which node did not")
    }
    if report.refused > 0 {
        bail!("the compiled program declined at run time; nothing was compared")
    }
    bail!("the whole program's stdout or exit status differs from node's")
}

/// `nts bind-gir Gtk-4.0 --out types [--gir-dir <dir>]... [--header|--package|--define NS:value]...`
///
/// Binds the named namespace and every one it includes, one `.d.ts`, one
/// `.values.ts` and one `.refused.txt` each. Any `--gir-dir` is searched
/// first, then `GI_GIR_PATH`, `XDG_DATA_DIRS` and the system directories.
/// `--header`, `--package` and `--define`, each `Namespace:value`, add to that
/// namespace what its GIR does not name (`bind_gir::Extra`), after what a
/// build adds by default (`gir_surface::command_extras`): the command binds
/// what a program built against the namespace sees, and the first line of
/// each file it writes names both.
fn bind_gir(rest: &[String]) -> Result<()> {
    let root = rest
        .iter()
        .find(|arg| !arg.starts_with("--"))
        .filter(|arg| {
            !rest
                .windows(2)
                .any(|pair| pair[0].starts_with("--") && pair[1] == **arg)
        })
        .ok_or_else(|| {
            anyhow::anyhow!("`nts bind-gir` needs a namespace, as in `nts bind-gir Gtk-4.0`")
        })?;
    let mut search: Vec<Utf8PathBuf> = rest
        .windows(2)
        .filter(|pair| pair[0] == "--gir-dir")
        .map(|pair| Utf8PathBuf::from(&pair[1]))
        .collect();
    search.extend(bind_gir::search_path());
    let out = rest.windows(2).find(|pair| pair[0] == "--out").map_or_else(
        || Utf8PathBuf::from("."),
        |pair| Utf8PathBuf::from(&pair[1]),
    );
    let mut extras = bind_gir::Extras::new();
    for pair in rest.windows(2) {
        let (flag, value) = (pair[0].as_str(), &pair[1]);
        if !matches!(flag, "--header" | "--package" | "--define") {
            continue;
        }
        let (namespace, value) = value.split_once(':').ok_or_else(|| {
            anyhow::anyhow!(
                "`{flag} {value}` names no namespace: write it `{flag} Gtk-4.0:{value}`"
            )
        })?;
        let extra = extras.entry(namespace.to_owned()).or_default();
        let into = match flag {
            "--header" => &mut extra.headers,
            "--package" => &mut extra.packages,
            _ => &mut extra.defines,
        };
        into.push(value.to_owned());
    }
    let extras = gir_surface::command_extras(root, &search, &extras);
    bind_gir::run(&bind_gir::Request {
        root: root.clone(),
        search,
        out,
        extras,
    })
}

/// A project's header to bind as the module: `--header native/Greeter.h`,
/// with `--include` for each directory its imports are found in and
/// `--project-symbols` for the directory its extracted graph is in. All
/// three, or none.
fn bind_objc_project(
    single: &dyn Fn(&str) -> Option<String>,
    repeated: &dyn Fn(&str) -> Vec<String>,
) -> Result<Option<bind_objc::Project>> {
    match (single("--header"), single("--project-symbols")) {
        (None, None) => Ok(None),
        (Some(header), Some(symbols)) => {
            let header = std::path::PathBuf::from(header);
            let mut search: Vec<std::path::PathBuf> = header
                .parent()
                .map(std::path::Path::to_path_buf)
                .into_iter()
                .collect();
            search.extend(
                repeated("--include")
                    .into_iter()
                    .map(std::path::PathBuf::from),
            );
            let frameworks = repeated("--framework-search")
                .into_iter()
                .map(std::path::PathBuf::from)
                .collect();
            Ok(Some(bind_objc::Project {
                header,
                search,
                frameworks,
                symbols: std::path::PathBuf::from(symbols),
                runtime_names: std::collections::BTreeMap::new(),
            }))
        }
        _ => anyhow::bail!(
            "`--header` binds a project's header and needs `--project-symbols`, the directory its graph was extracted into, and the other way about"
        ),
    }
}

/// `nts bind-objc --module objc:AppKit --framework AppKit --class NSWindow ...
/// [--protocol NSWindowDelegate ...] [--function CGColorSpaceCreateDeviceRGB ...] [--values appkit.values.ts]`
///
/// The SDK is `--sdk`, else `NTS_APPLE_SDK`, else the one
/// `tooling/apple/sync-sdk.sh` keeps: a real SDK, since zig's Darwin libc
/// has no frameworks to read. Swift's names come from the symbol graphs
/// `tooling/apple/symbolgraph.sh` fetched for that SDK, or from `--symbols`.
fn bind_objc(rest: &[String]) -> Result<()> {
    let repeated = |flag: &str| -> Vec<String> {
        rest.windows(2)
            .filter(|pair| pair[0] == flag)
            .map(|pair| pair[1].clone())
            .collect()
    };
    let single = |flag: &str| -> Option<String> {
        rest.windows(2)
            .find(|pair| pair[0] == flag)
            .map(|pair| pair[1].clone())
    };
    let sdk = single("--sdk")
        .or_else(|| std::env::var("NTS_APPLE_SDK").ok())
        .unwrap_or_else(|| apple_root().join("MacOSX.sdk").into_string());
    let request = bind_objc::Request {
        frameworks: repeated("--framework"),
        module: single("--module")
            .ok_or_else(|| anyhow::anyhow!("`nts bind-objc` needs `--module objc:<name>`"))?,
        classes: repeated("--class"),
        protocols: repeated("--protocol"),
        functions: repeated("--function"),
        names: repeated("--name"),
        package: rest.iter().any(|arg| arg == "--package"),
        sdk,
        target: single("--target").unwrap_or_else(|| "x86_64-apple-macos13".to_owned()),
        symbols: single("--symbols").map(std::path::PathBuf::from),
        records: std::collections::BTreeMap::new(),
        lent: bind_objc::Lent::default(),
        provided: std::collections::BTreeSet::new(),
        project: bind_objc_project(&single, &repeated)?,
    };
    if request.frameworks.is_empty()
        || (request.classes.is_empty() && request.names.is_empty() && !request.package)
    {
        anyhow::bail!(
            "`nts bind-objc` needs at least one `--framework`, and a `--class` or a `--name`"
        );
    }
    let output = bind_objc::run(&request)?;
    if let Some(path) = single("--witness") {
        std::fs::write(&path, &output.witness)
            .with_context(|| format!("writing the witness to {path}"))?;
    }
    if let Some(path) = single("--values") {
        std::fs::write(&path, &output.values)
            .with_context(|| format!("writing the values module to {path}"))?;
    }
    match single("--out") {
        Some(path) => {
            std::fs::write(&path, &output.binding)
                .with_context(|| format!("writing the binding to {path}"))?;
            println!("wrote {path}");
        }
        None => print!("{}", output.binding),
    }
    Ok(())
}

/// `nts bind-winmd Windows.Win32.UI.WindowsAndMessaging --out types [--winmd <file>] [--arch x86_64]`
///
/// Binds the named Win32 metadata namespaces, and declares every type they
/// reach in its own namespace's module: one `.d.ts`, one `.values.ts` and one
/// `.refused.txt` each.
fn bind_winmd(rest: &[String]) -> Result<()> {
    let flag = |name: &str| {
        rest.windows(2)
            .find(|pair| pair[0] == name)
            .map(|pair| pair[1].clone())
    };
    let namespaces: Vec<String> = rest
        .iter()
        .enumerate()
        .filter(|(at, arg)| !arg.starts_with("--") && (*at == 0 || !rest[at - 1].starts_with("--")))
        .map(|(_, arg)| arg.clone())
        .collect();
    if namespaces.is_empty() {
        bail!(
            "`nts bind-winmd` needs a namespace, as in `nts bind-winmd Windows.Win32.UI.WindowsAndMessaging`"
        );
    }
    bind_winmd::run(&bind_winmd::Request {
        namespaces,
        winmd: flag("--winmd").map_or_else(bind_winmd::default_winmd, Utf8PathBuf::from),
        out: flag("--out").map_or_else(|| Utf8PathBuf::from("."), Utf8PathBuf::from),
        arch: flag("--arch").unwrap_or_else(|| "x86_64".to_owned()),
    })
}

/// `nts bind-c --header sys/epoll.h --record epoll_event --fn epoll_ctl ...`
///
/// Repeatable flags rather than a request file: the command *is* the record of
/// how a binding was produced, and it belongs beside the generated file in a
/// script that can be re-run when a header moves.
fn bind_c(rest: &[String]) -> Result<()> {
    let repeated = |flag: &str| -> Vec<String> {
        rest.windows(2)
            .filter(|pair| pair[0] == flag)
            .map(|pair| pair[1].clone())
            .collect()
    };
    let single = |flag: &str| -> Option<String> {
        rest.windows(2)
            .find(|pair| pair[0] == flag)
            .map(|pair| pair[1].clone())
    };
    let request = bind::Request {
        headers: repeated("--header"),
        defines: repeated("--define"),
        module: single("--module")
            .ok_or_else(|| anyhow::anyhow!("`nts bind-c` needs `--module <name>`"))?,
        records: repeated("--record"),
        functions: repeated("--fn"),
        clang_args: repeated("--clang"),
        // `NAME` or `NAME:brand`. The brand defaults to `c_int`, which is what
        // C gives an unsuffixed integer constant and what most of these are.
        constants: repeated("--const")
            .iter()
            .map(|entry| match entry.split_once(':') {
                Some((name, brand)) => (name.to_owned(), brand.to_owned()),
                None => (entry.clone(), "c_int".to_owned()),
            })
            .collect(),
        no_escape: repeated("--no-escape")
            .iter()
            .map(|pair| {
                pair.split_once(':')
                    .map(|(f, p)| (f.to_owned(), p.to_owned()))
                    .ok_or_else(|| {
                        anyhow::anyhow!("`--no-escape` takes `function:parameter`, not `{pair}`")
                    })
            })
            .collect::<Result<_>>()?,
        aliases: repeated("--alias")
            .iter()
            .map(|pair| {
                pair.split_once('=')
                    .map(|(tag, name)| (tag.to_owned(), name.to_owned()))
                    .ok_or_else(|| anyhow::anyhow!("`--alias` takes `tag=Name`, not `{pair}`"))
            })
            .collect::<Result<_>>()?,
    };
    // Constants go to their own file, and a `.ts` rather than a `.d.ts`: a
    // declaration file cannot carry a value, so the two outputs are two things
    // and not one split in half.
    if !request.constants.is_empty() {
        let text = bind::constants(&request)?;
        match single("--constants-out") {
            Some(path) => {
                std::fs::write(&path, &text)
                    .with_context(|| format!("writing the constants to {path}"))?;
                println!("wrote {path}");
            }
            None => print!("{text}"),
        }
        if request.records.is_empty() && request.functions.is_empty() {
            return Ok(());
        }
    }
    let text = bind::run(&request)?;
    match single("--out") {
        Some(path) => {
            std::fs::write(&path, &text)
                .with_context(|| format!("writing the binding to {path}"))?;
            println!("wrote {path}");
        }
        None => print!("{text}"),
    }
    Ok(())
}

/// What this command does, for somebody who has not read `main.rs`.
///
/// **Only what is built.** A usage listing a command that refuses, or a flag
/// that parses and does nothing, is the same promise a config field nothing
/// reads makes -- so this is checked against the dispatch below by a test
/// rather than kept in step by hand.
fn usage() {
    println!(
        "\
nts {version} -- compile TypeScript ahead of time

USAGE
  nts <command> [project] [options]

`project` is a directory, or the `tsconfig.json` in it. Defaults to the
current directory.

BUILDING
  build        build every product `nts.config.ts` declares, for every target
  check        compile, run, and compare against node (--json)

EMITTING
  emit         emit --backends c,llvm,jvm into --out/<backend>, sharing raw lowering
  emit-c       render the program as C, to --out or stdout
  emit-llvm    render the program as textual LLVM IR, to stdout (--os windows;
               --count-operations for tooling/memory's counting build)
  emit-jvm     render the program as class files, to --out
  emit-wasm    retired; see docs/targets/wasm.md

BINDINGS
  bind-c       generate a TypeScript declaration from a C header
  bind-objc    generate an objc: declaration from macOS framework headers
  bind-gir     generate TypeScript declarations from GObject introspection
  bind-winmd   generate TypeScript declarations from Windows (Win32) metadata
  bind         generate declarations and a binding table from class files
  deps         acquire the TypeScript behind this project's dependencies
  node-deps    prepare bundled native libraries from an explicit build request

INSPECTING
  frontend     what the frontend answered, before lowering
  bench-workload  show the benchmark harness's numeric call as JSON
                  takes <case.ts> <tsconfig.json> --json
  types        every type the frontend resolved, as the schema records it
  hir          the lowered program; --prepared [--backend c|llvm|jvm] shows backend preparation
               --entry-decisions lists the prepared --rc entry decisions
  stats        what preparation did to the program, as `key value` counts (takes hir --prepared's flags)
  regions      which calls a region could serve under --rc, and why each other one cannot
               --census: the stage-2 memory census as JSON; --compare: every context whose
               stage-2 home differs from today's placement, with its witness, as JSON
  contents-census  JSON census of bounded content proofs and failed writer contracts (requires --rc)
  expect-ir    check the sources' `// expect-ir:` facts against the program each named backend receives
  facts        the facts lowering derived; --prepared for the prepared program
  refusals     every construct this program was refused for, with its reason
  layouts      the object layouts the program produces
  modules      the modules the program is made of
  erasure      what the program does with its `any` and `unknown` values
  receivers    every field access, by what its receiver is typed as
  providers    the builtin providers and what each profile chooses; with a project, what each
               product's target resolves (--profile <id>, --product <name>, --json);
               --census prints the resolution census (--json, or --write <path>)

  help         this
  version      version, snapshot schema, and the native frontend

CHECKER
  --checkers <n>     native checker count (1..256); overrides NTS_CHECKERS
  NTS_CHECKERS       checker count for batch runners (1 per worker process)
                     Default: the native compiler chooses its pool size

`nts frontend` exit status
  0 clean capture; 2 completed capture with checker errors; 1 capture failed

`nts build` options
  --out <dir>        where artifacts go. Default `<project>/.nts/build`
  --product <name>   build one product rather than all of them
  --os <os>          build only the targets whose OS is this
  --partial          allow a cut program for experiments; record its refusals
  --no-acquire       do not fetch dependencies first
  --rc               count references instead of never freeing: lowering
                     inserts retains and releases and the runtime is compiled
                     to free (-DNTS_PROVIDER_RC). Also read by emit-c, which
                     prints the define for you to pass, and by hir

The config is `nts.config.ts` beside the project's `tsconfig.json`. See
docs/nts-config.md for what it declares.",
        version = env!("CARGO_PKG_VERSION")
    );
}

/// Which binary this is, so "am I holding a stale one" has an answer.
///
/// **Identity, not provenance, and the difference is the whole of it.** This
/// cannot say which commit produced the binary -- nothing here records that --
/// so it does not pretend to. What it can say is *when this file was linked*,
/// which answers the question that actually gets asked: is what I am running
/// older than the change I am looking for?
///
/// It cost an hour of one session to not have. A probe reproduced a defect that
/// had been fixed, on a binary built before the fix, and reading it as a
/// regression in someone else's change took a `git merge-base` to rule out --
/// an answer only available to somebody standing in the repository.
///
/// Epoch seconds rather than a formatted date, because the comparison a person
/// makes is against `git log -1 --format=%ct <commit>`, and a date they have to
/// parse back is one more step between them and the answer. The line says so.
///
/// **And it is sound in one direction only, which the line also says.** Linked
/// *before* a commit proves the binary predates it. Linked *after* proves
/// nothing -- a rebuild without a pull gives a fresh mtime over old source. The
/// first version of this line read "older ... means stale", which is the true
/// half stated as though it were both.
fn binary_identity() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    println!("binary {}", exe.display());
    let linked = exe
        .metadata()
        .and_then(|at| at.modified())
        .ok()
        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|since| since.as_secs());
    if let Some(linked) = linked {
        println!(
            "linked {linked} -- below `git log -1 --format=%ct <commit>` means it \
             predates that commit; above proves nothing, a rebuild is not a pull"
        );
    }
}

const WASM_REBUILD_NOTICE: &str =
    "the Wasm backend is being rebuilt on Binaryen; see docs/targets/wasm.md";

#[derive(Debug)]
struct RetiredWasm;
impl std::fmt::Display for RetiredWasm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(WASM_REBUILD_NOTICE)
    }
}
impl std::error::Error for RetiredWasm {}

/// What was asked for, or `None` when the answer was the usage.
///
/// **`--help` anywhere, not only alone.** `nts build --help` treated `--help`
/// as the project path and reported that there is no config beside it -- and
/// that is the spelling a person reaches for *after* they know the command
/// exists, so it is the more likely of the two to be typed.
fn arguments() -> Result<Option<Vec<String>>> {
    let given: Vec<String> = std::env::args().skip(1).collect();
    let retired = given.first().is_some_and(|command| command == "emit-wasm")
        || (given.first().is_some_and(|command| command == "build")
            && (given
                .windows(2)
                .any(|pair| pair[0] == "--target" && pair[1] == "wasm")
                || given.iter().any(|arg| arg == "--target=wasm")));
    if retired {
        return Err(RetiredWasm.into());
    }
    if arguments::validate(&given).map_err(anyhow::Error::msg)? {
        usage();
        return Ok(None);
    }
    Ok(Some(given))
}

fn main() -> Result<std::process::ExitCode> {
    let worker = std::thread::Builder::new()
        .name("nts".to_owned())
        .stack_size(nts_core::COMPILER_STACK_BYTES)
        .spawn(run_command)
        .context("starting the compiler thread")?;
    match worker.join() {
        Ok(Err(error)) if error.is::<RetiredWasm>() => {
            eprintln!("{error}");
            Ok(std::process::ExitCode::FAILURE)
        }
        Ok(Err(error)) if error.is::<CompletedFrontendDiagnostics>() => {
            eprintln!("Error: {error}");
            Ok(std::process::ExitCode::from(2))
        }
        Ok(result) => result.map(|()| std::process::ExitCode::SUCCESS),
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

// A dispatch table, one arm per command: it grows by one line a command, and
// the usage test reads its arms as written, so it is not folded to fit.
#[allow(clippy::too_many_lines)]
fn run_command() -> Result<()> {
    let Some(given) = arguments()? else {
        return Ok(());
    };
    let mut args = given.into_iter();
    match args.next().as_deref() {
        Some("frontend") => {
            let rest: Vec<String> = args.collect();
            let tsconfig = project(&rest)?;
            frontend(&tsconfig)
        }
        Some("bench-workload") => bench_workload(&args.collect::<Vec<_>>()),
        Some("build") => build(&args.collect::<Vec<String>>()),
        Some("providers") => providers::command(&args.collect::<Vec<String>>()),
        Some("node-deps") => node_dependencies::command(&args.collect::<Vec<String>>()),
        Some("check") => check(&args.collect::<Vec<String>>()),
        // `bind-c`, not `bind`: `bind` is the Java binding generator below, and
        // an arm added above it silently shadowed that command. Named for what
        // it emits, the way `emit-c` is.
        Some("bind-c") => bind_c(&args.collect::<Vec<String>>()),
        Some("bind-objc") => bind_objc(&args.collect::<Vec<String>>()),
        Some("bind-gir") => bind_gir(&args.collect::<Vec<String>>()),
        Some("bind-winmd") => bind_winmd(&args.collect::<Vec<String>>()),
        Some("emit") => multi_emit::command(&args.collect::<Vec<_>>(), Emission::from_flags()),
        Some("emit-c") => {
            let rest: Vec<String> = args.collect();
            // Through `project`, like every other command that builds a
            // program. It used to scan for the first non-`--` argument itself,
            // which found the same path *and* skipped dependency acquisition --
            // so `emit-c`, the most build-like command there is, was the one
            // that refused an imported name as a builtin. `project` already
            // knows `--out` takes a value, which is the reason the hand-rolled
            // scan existed.
            let tsconfig = project(&rest)?;
            // `--out <dir>` writes the program *and* the runtime, which is what
            // it takes to compile anything. Without it the program goes to
            // stdout, which is convenient to read and not enough to build.
            let out = rest
                .iter()
                .position(|a| a == "--out")
                .and_then(|at| rest.get(at + 1))
                .map(Utf8PathBuf::from);
            let emission = Emission {
                census: rest.iter().any(|arg| arg == "--memory-census"),
                ..Emission::from_flags().for_backend("c", host_os())?
            };
            emit_c(&tsconfig, out.as_deref(), emission).map(|_| ())
        }
        // The second backend, reading the same HIR. Textual, so it can be read
        // the way `program.c` can -- which is how three bugs were found in the
        // week before it existed.
        // `--os windows` renders it for another OS's calling convention, which
        // is how that convention is read without a machine that runs it.
        //
        // `--out <dir>` writes a buildable program, as `emit-c --out` does:
        // the same runtime, entry point and loop host, with `program.ll` in
        // `program.c`'s place. That is the build `nts build` already makes for
        // an `llvm` product; a conformance run needs it without a config.
        Some("emit-llvm") => {
            let rest: Vec<String> = args.collect();
            let os = rest
                .windows(2)
                .find(|pair| pair[0] == "--os")
                .map_or(host_os(), |pair| pair[1].as_str());
            let platform = llvm_platform(os, host_arch());
            let out = rest
                .iter()
                .position(|a| a == "--out")
                .and_then(|at| rest.get(at + 1))
                .map(Utf8PathBuf::from);
            // `tooling/memory`'s counting build: an LLVM module, unlike C,
            // has no preprocessor to decide it later.
            let emission = Emission {
                census: rest.iter().any(|arg| arg == "--memory-census"),
                counting: if rest.iter().any(|arg| arg == "--count-operations") {
                    nts_codegen_common::release::Counting::Operations
                } else {
                    nts_codegen_common::release::Counting::Off
                },
                ..Emission::from_flags().for_backend("llvm", os)?
            };
            if emission.census && out.is_none() {
                bail!("--memory-census requires --out and --rc");
            }
            match out {
                Some(out) => emit_c(
                    &project(&rest)?,
                    Some(&out),
                    Emission {
                        llvm: Some(platform),
                        ..emission
                    },
                )
                .map(|_| ()),
                None => emit_llvm(&project(&rest)?, emission, platform),
            }
        }
        // The third backend. Not textual, so `--text` renders the listing that
        // stands in for reading `program.c` -- disassembled from the bytes
        // rather than logged while writing them, so it and `javap -c` are two
        // readings of the same class rather than one opinion twice.
        Some("emit-jvm") => {
            let rest: Vec<String> = args.collect();
            let out = rest
                .iter()
                .position(|arg| arg == "--out")
                .and_then(|at| rest.get(at + 1))
                .map(Utf8PathBuf::from);
            emit_jvm(
                &project(&rest)?,
                out.as_deref(),
                rest.iter().any(|arg| arg == "--text"),
                Emission::from_flags().for_backend("jvm", host_os())?,
            )
            .map(drop)
        }
        Some("emit-wasm") => Err(RetiredWasm.into()),
        // Every type the frontend resolved, as the schema records it. A
        // lowering refusal names a *type*, and until now there was no way to see
        // what that type actually is — which is a scavenger hunt for anyone
        // working on representation.
        Some("types") => {
            let rest: Vec<String> = args.collect();
            print_types(&project(&rest)?)
        }
        Some("hir") => {
            let rest: Vec<String> = args.collect();
            let tsconfig = project(&rest)?;
            dump_hir(&tsconfig)
        }
        // What preparation did to a program, as counts: the `Prepared`
        // counters nothing printed, and what the prepared program holds --
        // erasures, calls by kind, typed signatures. One `key value` line each,
        // in a fixed order, so a run can record them per case and a change can
        // be read as a diff of numbers rather than of listings. Takes
        // `hir --prepared`'s flags (`--backend`, `--rc`, `--main`).
        Some("stats") => {
            let rest: Vec<String> = args.collect();
            dump_stats(&project(&rest)?)
        }
        // Which calls a region could serve (`hir::regions`), and the first
        // reason each other candidate cannot: the counts, the reasons ranked,
        // then every candidate. Takes `stats`' flags; reports only under
        // `--rc`, the one provider a region is for.
        Some("regions") => {
            let rest: Vec<String> = args.collect();
            let census = rest.iter().any(|arg| arg == "--census");
            if census && rest.iter().any(|arg| arg == "--compare") {
                bail!("--census and --compare are two projections; ask for one");
            }
            let view = if census {
                MemoryView::Census
            } else if rest.iter().any(|arg| arg == "--compare") {
                MemoryView::Comparison
            } else {
                MemoryView::Listing
            };
            dump_regions(&project(&rest)?, view)
        }
        // Read-only JSON census of the same bounded content provider used by
        // cleanup and arithmetic. No written generic argument selects a layout.
        Some("contents-census") => {
            let rest: Vec<String> = args.collect();
            contents_census::command(&project(&rest)?)
        }
        // The `// expect-ir:` facts in the project's sources, each checked
        // against the program every backend it names receives.
        Some("expect-ir") => {
            let rest: Vec<String> = args.collect();
            check_expectations(&project(&rest)?)
        }
        // `--obligations`: every store into a slot of a written scalar kind
        // -- a native argument, a native store, a written parameter -- and
        // whether the range analysis proves the value fits
        // (docs/records/notebooks/scalar-numbers.md, step 1). Report only. `--tsv` for tools.
        Some("facts") => {
            let rest: Vec<String> = args.collect();
            let tsconfig = project(&rest)?;
            if rest.iter().any(|arg| arg == "--obligations") {
                return dump_obligations(&tsconfig, rest.iter().any(|arg| arg == "--tsv"));
            }
            if rest.iter().any(|arg| arg == "--strict") {
                return dump_strict(&tsconfig);
            }
            dump_facts(&tsconfig, rest.iter().any(|arg| arg == "--prepared"))
        }
        Some("refusals") => {
            let rest: Vec<String> = args.collect();
            let tsconfig = project(&rest)?;
            dump_refusals(&tsconfig)
        }
        // Every layout, with its fields in order, its base, and the type ids
        // that share it.
        //
        // The instrument that was missing. `same_shape` merges layouts, and a
        // wrong merge is invisible in every answer a program computes until it
        // is a wrong field offset or a base that is not a prefix -- two of
        // those in one day, and both were diagnosed by reading generated C for
        // want of a way to ask the compiler directly. `types` prints what the
        // checker said and this prints what was made of it, which is the half
        // the merge decides.
        Some("layouts") => {
            let rest: Vec<String> = args.collect();
            dump_layouts(&project(&rest)?)
        }
        // The module graph, and the order it implies. The instrument comes
        // before anything depends on the order: evaluation order is one of the
        // few places where a wrong answer looks exactly like a right one, so it
        // has to be visible.
        Some("modules") => {
            let rest: Vec<String> = args.collect();
            dump_modules(&project(&rest)?)
        }
        // What a program does with its `any` and `unknown` values.
        //
        // `docs/records/notebooks/any-unknown.md` argues for whole-program representation
        // analysis from a table its author counted by hand, and says outright
        // that the compiler should produce that table itself. This is the
        // instrument that does, and it exists before the representation on
        // purpose: the numbers decide whether the design is right.
        Some("erasure") => {
            let rest: Vec<String> = args.collect();
            dump_erasure(&project(&rest)?, rest.iter().any(|a| a == "--sites"))
        }
        // `erasure`'s instrument, for the interface decision. See `dump_receivers`.
        Some("receivers") => dump_receivers(&args.collect::<Vec<String>>()),
        // Acquire the TypeScript behind this project's dependencies, and say
        // what could not be acquired. `docs/records/notebooks/npm-deps-plan.md` is why this is a
        // report as much as an action: there is no JavaScript fallback, so a
        // dependency the compiler cannot take has to be visible before a build
        // fails on it.
        // Read a jar, write the declarations and the binding table beside each
        // other. `docs/records/notebooks/jvm-interop.md` has quoted this command since its first
        // draft and it answered `unknown command` until now; the generator
        // lived in `cargo run --example bind` behind a shell script.
        Some("bind") => {
            let rest: Vec<String> = args.collect();
            bind_java(&rest)
        }
        Some("deps") => {
            let rest: Vec<String> = args.collect();
            deps(&rest)
        }
        Some("version") => {
            println!("nts {}", env!("CARGO_PKG_VERSION"));
            println!("snapshot schema v{SCHEMA_VERSION}");
            let frontend = nts_frontend_tsrs::VERSION;
            println!(
                "frontend tsrs {} ({})",
                frontend.tsrs_version, frontend.tsrs_commit
            );
            println!("TypeScript commit {}", frontend.typescript_commit);
            for patch in frontend.patches {
                println!("tsrs local patch {} {}", patch.id, patch.sha256);
            }
            println!("source digest {}", env!("NTS_SOURCE_DIGEST"));
            binary_identity();
            Ok(())
        }
        // **`nts` alone used to print the version banner and exit zero**, which
        // tells someone who has just installed it nothing about what it does.
        // `--help` answered `unknown command \`--help\``, which is the one
        // spelling every other tool on the machine accepts. A build tool whose
        // own surface has to be read out of `main.rs` is not finished, whatever
        // it can build.
        None | Some("help" | "--help" | "-h") => {
            usage();
            Ok(())
        }
        Some(other) => bail!(
            "unknown command `{other}`. `nts help` lists them; `nts version` prints \
             the version"
        ),
    }
}

/// A jar, unpacked into a directory this run owns.
///
/// **`nts-jvm-emitter` has no zip dependency and will not grow one to open an
/// archive the caller's machine can already open.** The workspace manifest
/// says every external dependency is a maintenance obligation, and a zip plus
/// a deflate crate would be two. `unzip` is already on any machine that has a
/// jar to bind.
fn unpacked(archive: &Utf8Path) -> Result<Utf8PathBuf> {
    let into = Utf8PathBuf::from(format!(
        "{}/nts-bind-{}",
        std::env::temp_dir().display(),
        std::process::id()
    ));
    std::fs::create_dir_all(&into)?;
    let status = std::process::Command::new("unzip")
        .args(["-o", "-q", archive.as_str(), "-d", into.as_str()])
        .status()
        .map_err(|why| anyhow!("could not run `unzip`, which --jar needs: {why}"))?;
    if !status.success() {
        bail!("`unzip` could not read {archive}");
    }
    Ok(into)
}

/// The member list `--members` names, as the binder wants it.
///
/// Blank lines and `#`-comments are skipped so the list can explain itself,
/// and `.` becomes `/` so a curator writes `java.util.Map#get` rather than the
/// binary name. `None` keeps everything, which is what binding somebody's jar
/// wants -- there the closure is the point.
fn curated(path: Option<&Utf8PathBuf>) -> Result<Option<std::collections::BTreeSet<String>>> {
    let Some(path) = path else { return Ok(None) };
    let text = std::fs::read_to_string(path.as_std_path())
        .map_err(|why| anyhow!("cannot read {path}: {why}"))?;
    Ok(Some(
        text.lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(|line| line.replace('.', "/"))
            .collect(),
    ))
}

/// Read the never-null members from an overrides file.
///
/// The shape is one entry per class, because that is how a person reads a jar:
///
/// ```json
/// { "com.example.Catalog": { "nullability": { "name()Ljava/lang/String;": "nonnull" } } }
/// ```
///
/// Keys beginning `//` are comments -- JSON has none, and a file describing
/// decisions needs somewhere to say why.
///
/// **A value other than `nonnull` is an error rather than a skip.** `"nullable"`
/// is the default and writing it would be harmless; anything else is a typo, and
/// a typo silently ignored here produces exactly the file the author was trying
/// to correct.
fn nonnull_overrides(path: &Utf8Path) -> Result<std::collections::BTreeSet<String>> {
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {path}"))?;
    let root: serde_json::Value =
        serde_json::from_str(&text).with_context(|| format!("parsing {path}"))?;
    let classes = root
        .as_object()
        .ok_or_else(|| anyhow!("{path}: the top level is not an object"))?;
    let mut out = std::collections::BTreeSet::new();
    for (class, body) in classes {
        if class.starts_with("//") {
            continue;
        }
        let Some(nullability) = body
            .get("nullability")
            .and_then(serde_json::Value::as_object)
        else {
            continue;
        };
        for (member, how) in nullability {
            if member.starts_with("//") {
                continue;
            }
            match how.as_str() {
                Some("nonnull") => {
                    out.insert(format!("{class}#{member}"));
                }
                Some("nullable") => {}
                other => bail!(
                    "{path}: {class}#{member} says {:?}; the values are \"nonnull\" and \"nullable\"",
                    other.unwrap_or("a non-string")
                ),
            }
        }
    }
    Ok(out)
}

/// `nts bind` -- a jar or a directory of class files in, TypeScript
/// declarations with JVM contracts in `JSDoc` out.
///
/// ```text
/// nts bind --jar app.jar     --package com.example --out types/
/// nts bind --classes out/cls --package com.example --out types/
/// ```
///
#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn bind_java(args: &[String]) -> Result<()> {
    let mut jar: Option<Utf8PathBuf> = None;
    let mut classes: Option<Utf8PathBuf> = None;
    let mut package: Option<String> = None;
    let mut out: Option<Utf8PathBuf> = None;
    let mut prelude = false;
    let mut self_contained = false;
    let mut members: Option<Utf8PathBuf> = None;
    let mut overrides: Option<Utf8PathBuf> = None;
    let mut at = 0;
    while at < args.len() {
        let value = |at: usize, what: &str| -> Result<String> {
            args.get(at + 1)
                .cloned()
                .ok_or_else(|| anyhow!("`{what}` needs a value"))
        };
        match args[at].as_str() {
            "--jar" => {
                jar = Some(Utf8PathBuf::from(value(at, "--jar")?));
                at += 2;
            }
            "--classes" => {
                classes = Some(Utf8PathBuf::from(value(at, "--classes")?));
                at += 2;
            }
            "--package" => {
                package = Some(value(at, "--package")?);
                at += 2;
            }
            "--out" => {
                out = Some(Utf8PathBuf::from(value(at, "--out")?));
                at += 2;
            }
            "--prelude" => {
                prelude = true;
                at += 1;
            }
            "--self-contained" => {
                self_contained = true;
                at += 1;
            }
            "--members" => {
                members = Some(Utf8PathBuf::from(value(at, "--members")?));
                at += 2;
            }
            "--overrides" => {
                overrides = Some(Utf8PathBuf::from(value(at, "--overrides")?));
                at += 2;
            }
            // Refused rather than ignored. A misspelled flag that is skipped
            // produces a correct-looking file built with the wrong options.
            other => bail!(
                "unknown argument `{other}`; nts bind takes --jar or --classes, --package, --out, --prelude, --self-contained, --members, --overrides"
            ),
        }
    }
    // **What the class file cannot say**, supplied out of band.
    //
    // An unannotated reference return becomes `T | null` and that is the only
    // sound default -- guessing non-null produces the NPE the type system
    // promised could not happen. The cost lands on a jar that carries no
    // annotations at all, where every call site then narrows a value its author
    // knows is never null.
    //
    // The file was checked in beside `java-from-ts` from that project's first
    // commit, documented in `docs/records/notebooks/jvm-interop.md`, and **read by nothing** until
    // 2026-09-15. The project's own `Catalog.java` says `describe` "is marked
    // and `name` is not, so the generator has to distinguish", and the generator
    // could not: both rendered `string | null` and there was no mechanism to
    // tell them apart.
    if let Some(path) = &overrides {
        nts_jvm_emitter::bind::set_nonnull(nonnull_overrides(path)?);
    }
    let (Some(package), Some(out)) = (package, out) else {
        bail!("nts bind needs --package and --out");
    };
    let root = match (jar, classes) {
        (Some(_), Some(_)) => bail!("--jar and --classes name the same input two ways; give one"),
        (None, None) => bail!("nts bind needs --jar or --classes"),
        (None, Some(directory)) => directory,
        // **A jar is a zip and this crate deliberately has no zip dependency**
        // -- the workspace manifest says every external dependency is a
        // maintenance obligation, and a zip plus a deflate crate would be two.
        // `unzip` is already on the machine that has a jar.
        (Some(archive), None) => unpacked(&archive)?,
    };
    // **Exactly this package, and no anonymous classes.**
    //
    // `ends_with` on the parent looked right and was not: a class in the
    // *default* package has an empty parent, and every path ends with the
    // empty path, so `Demo.class` sitting beside the tree came out as a member
    // of `com.example.ui`.
    //
    // Anonymous classes -- `Loader$1`, the compiler's name for an inline
    // `new OnBytes() { ... }` -- are excluded because no source can name one,
    // so a declaration for it is surface nobody can call. Excluding them here
    // is what lets a caller say `--package` and stop, instead of listing every
    // class by hand to leave the synthetic ones out.
    let want = package.replace('.', "/");
    let names = nts_jvm_emitter::bind::classes_under(root.as_std_path())
        .into_iter()
        .filter(|name| match name.rsplit_once('/') {
            Some((prefix, _)) => prefix == want,
            None => want.is_empty(),
        })
        .filter(|name| {
            !name
                .rsplit('/')
                .next()
                .unwrap_or(name)
                .split('$')
                .skip(1)
                .any(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
        })
        .collect::<Vec<_>>();
    if names.is_empty() {
        bail!("no class files for package `{package}` under {root}");
    }
    // **A curated prelude has to close.** With `--self-contained` a member
    // that mentions a class outside this tree is left out instead of rendered
    // against a type nothing declares -- which is a `.d.ts` that does not
    // compile, measured at 60 errors before this existed. The count is printed
    // below rather than swallowed: leaving a member out is a decision.
    // **A curated prelude is a vocabulary, not a jar.** `java.lang.Integer`
    // has fifty methods and a caller wants three. Naming the members is how a
    // person curates one. JVM contracts stay attached to the selected members.
    //
    // Blank lines and `#`-comments are skipped so the list can explain itself.
    nts_jvm_emitter::bind::keep_members(curated(members.as_ref())?);
    nts_jvm_emitter::bind::prune_to(self_contained.then(|| {
        nts_jvm_emitter::bind::classes_under(root.as_std_path())
            .into_iter()
            .collect()
    }));
    let resolve = nts_jvm_emitter::bind::FromDirectory(root.as_std_path().to_path_buf());
    let mut bodies = Vec::new();
    for name in &names {
        let path = root.as_std_path().join(format!("{name}.class"));
        let bytes =
            std::fs::read(&path).map_err(|why| anyhow!("cannot read {}: {why}", path.display()))?;
        let class = nts_jvm_emitter::read::class_file(&bytes)
            .map_err(|why| anyhow!("{}: {why}", path.display()))?;
        // Refuse by name, never half-emit: a declaration file that silently
        // dropped a member is one a caller trusts.
        let text = nts_jvm_emitter::bind::declarations_with(&class, &resolve)
            .map_err(|why| anyhow!("refused {why}"))?;
        bodies.push((name.clone(), text));
    }
    let text = if prelude {
        nts_jvm_emitter::bind::namespace_of(&package, &bodies)
    } else {
        nts_jvm_emitter::bind::module_of(&package, &bodies)
    };
    std::fs::create_dir_all(&out)?;
    let stem = if prelude {
        format!("{package}.prelude")
    } else {
        package.clone()
    };
    let declarations = out.join(format!("{stem}.d.ts"));
    std::fs::write(&declarations, &text)?;
    println!("nts bind: {} class(es) -> {declarations}", names.len());
    if self_contained {
        println!(
            "nts bind: {} member(s) left out, mentioning classes outside this tree",
            nts_jvm_emitter::bind::pruned()
        );
    }
    Ok(())
}

/// Print a snapshot's warnings, then fail if it does not typecheck.
///
/// Warnings go out whether or not it typechecks: a partial type graph
/// (NTS0002) or an unanswered type (NTS0003) makes every refusal below it
/// suspect, so a consumer that showed diagnostics only on error would hide the
/// one diagnostic that explains the others.
fn report_snapshot_diagnostics(snapshot: &nts_semantic_schema::SemanticSnapshot) -> Result<()> {
    emission::snapshot_diagnostics(snapshot, &mut EmissionReport::live())
}

/// Whether the type graph is whole, and if not why.
///
/// A budget stop is explicit; native checker views have no transport-level
/// unanswered-query state.
fn report_graph_health(stats: &nts_frontend_ts::FrontendStats) {
    if stats.decomposition_exhausted {
        println!("  NOTE           budget exhausted; the type graph is partial");
    }
}

/// Show what the number analysis proves, value by value.
///
/// Exists so that a specialization strategy is chosen against evidence rather
/// than against a guess about what real code looks like. The interesting column
/// is the last one: what fraction of a function's numbers are provably integers,
/// and which ones are not.
/// Every layout, and whether each one's base really is its prefix.
///
/// The check at the end is `verify::check_layouts` restated as a report rather
/// than a refusal: a base named here has to be laid out as the prefix every
/// backend already treats it as, and when it is not, seeing both field lists
/// side by side is the whole diagnosis.
/// What an addon would publish.
///
/// Invisible until it was printed: an export the wrapper cannot represent is
/// dropped silently, so a missing one costs a test failure naming nothing
/// rather than a diagnostic.
fn print_public_api(program: &hir::Program) {
    if program.public_api.is_empty() && program.public_namespaces.is_empty() {
        return;
    }
    println!("\npublic api");
    let names = |emitted: &str| program.funcs.iter().any(|func| func.name == emitted);
    // Three answers, not two. A published name that no function answers to is
    // not necessarily absent: `export const version = "2.1.0"` is a *global*,
    // and reporting it as a missing function is how the addon backend used to
    // describe it too -- "is not a function this backend can name", which reads
    // like a gap and was a shape.
    let missing = |emitted: &str| {
        if names(emitted) {
            ""
        } else if program
            .globals
            .iter()
            .any(|global| global.name == emitted && global.exported)
        {
            "   (a value)"
        } else {
            "   (no function or value of that name)"
        }
    };
    for (emitted, published) in &program.public_api {
        println!("  {published} -> {emitted}{}", missing(emitted));
    }
    // A namespace and its members, which this printed nothing about while the
    // built addon published one. The Node lane read the omission as a missing
    // export and reported `punycode` as four of six on the evening `ucs2`
    // started working -- understated by the export that had just been
    // repaired, by the instrument that exists to say so.
    for (namespace, members) in &program.public_namespaces {
        println!("  {namespace} (namespace)");
        for (property, emitted) in members {
            println!("    {property} -> {emitted}{}", missing(emitted));
        }
    }
}

/// Construct the requested project's native checker and install its source stages.
fn frontend_for(tsconfig: &Utf8Path) -> Result<Frontend> {
    let cwd = Utf8PathBuf::from_path_buf(std::env::current_dir()?)
        .map_err(|path| anyhow!("the current directory is not UTF-8: {}", path.display()))?;
    let mut source = Frontend::new(cwd);
    if let Some(count) = checkers::from_process()? {
        source = source.with_checkers(count);
    }
    for_project(source, tsconfig)
}

/// Compile/inspect a project under the same policy as core's raw lowering.
/// Native-only reporting uses `capture_native_project`, so diagnostic audits
/// retain the checker's original output even for non-strict audit inputs.
fn capture_project(
    source: &mut Frontend,
    tsconfig: &Utf8Path,
) -> Result<nts_semantic_schema::SemanticSnapshot> {
    let snapshot = record_compilation(source.snapshot_for_compilation(tsconfig)?, tsconfig)?;
    let rejected = hir::project_policy::strict_rejections(&snapshot);
    if !rejected.is_empty() {
        let mut locations = SourceLocations::new(&snapshot.sources);
        for diagnostic in &rejected {
            eprintln!("{}", locations.diagnostic_line(diagnostic));
        }
        bail!("the project does not meet strict compilation requirements");
    }
    Ok(snapshot)
}

/// Capture once, then preserve dependency evidence from those same diagnostics.
fn capture_native_project(
    source: &mut Frontend,
    tsconfig: &Utf8Path,
) -> Result<nts_semantic_schema::SemanticSnapshot> {
    record_compilation(source.snapshot(tsconfig)?, tsconfig)
}

fn record_compilation(
    snapshot: nts_semantic_schema::SemanticSnapshot,
    tsconfig: &Utf8Path,
) -> Result<nts_semantic_schema::SemanticSnapshot> {
    let diagnostics: Vec<_> = snapshot
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == nts_diagnostics::Severity::Error)
        .map(|diagnostic| nts_deps::resolution::Diagnostic {
            file: snapshot.sources[diagnostic.primary.file.0 as usize]
                .display_path
                .clone(),
            code: diagnostic.code.clone(),
            message: diagnostic.message.clone(),
        })
        .collect();
    nts_deps::record_compilation(tsconfig, &diagnostics)?;
    Ok(snapshot)
}

/// Every project command installs the same generated bindings and React stage.
fn for_project(mut source: Frontend, tsconfig: &Utf8Path) -> Result<Frontend> {
    let Some(config) = nts_build::config::beside(tsconfig) else {
        // Without a project config, use the same host OS the build derives
        // its default ABI from. GIR bindings only add files for a GIR import.
        if host_os() == "linux" {
            source = source.with_generated(Box::new(gir_surface::GirBindings::default()));
        }
        return Ok(source);
    };
    let resolved = nts_build::config::resolve(&config)?;
    // What a target types every program against, a project's config not
    // listing it: `target.chromium()`'s DOM. One program per project, so every
    // target's -- as one generator serves them all, below.
    let mut surface: Vec<Utf8PathBuf> = Vec::new();
    for file in resolved
        .products
        .values()
        .flat_map(|product| product.targets.iter())
        .flat_map(|target| target.surface.iter())
    {
        if !surface.contains(file) {
            surface.push(file.clone());
        }
    }
    if !surface.is_empty() {
        source = source.with_added(&surface);
    }
    // A program for macOS or iOS has its Objective-C binding generated from
    // what it imports (`objc_bindings`).
    let apple: Vec<nts_build::config::Target> = resolved
        .products
        .values()
        .flat_map(|product| product.targets.iter())
        .filter(|target| matches!(target.os.as_str(), "macos" | "ios"))
        .cloned()
        .collect();
    // A program for Windows has the Windows Runtime's packages installed
    // from the store when it imports a `winrt:` or `c:Windows.Win32.*`
    // module (`windows_surface`).
    // Any other has GTK's when it imports a `c:` module this machine has GIR
    // for (`gir_surface`). One generator per program: a project for two of
    // these platforms at once would need them composed, which nothing asks
    // for yet.
    let windows = resolved
        .products
        .values()
        .flat_map(|product| product.targets.iter())
        .any(|target| target.os == "windows");
    source = if windows {
        source.with_generated(Box::new(windows_surface::WindowsBindings::default()))
    } else if apple.is_empty() {
        let extras: bind_gir::Extras = resolved
            .gir_extras
            .iter()
            .map(|(namespace, extra)| {
                (
                    namespace.clone(),
                    bind_gir::Extra {
                        headers: extra.headers.clone(),
                        packages: extra.packages.clone(),
                        defines: extra.defines.clone(),
                    },
                )
            })
            .collect();
        source.with_generated(Box::new(gir_surface::GirBindings::new(
            resolved.gi.clone(),
            extras,
        )))
    } else {
        let package = config.parent().unwrap_or_else(|| Utf8Path::new("."));
        let native = resolved
            .native
            .iter()
            .map(|entry| package.join(&entry.dir))
            .collect();
        source.with_generated(Box::new(objc_bindings::ObjcBindings::new(
            apple,
            native,
            package.to_path_buf(),
            resolved.dependencies.clone(),
        )))
    };
    let Some(react) = resolved.react else {
        return Ok(source);
    };
    let mut options = nts_react::stage::default_options();
    options["shouldCompile"] = react.compiler.into();
    if let Some(mode) = react.compilation_mode {
        options["compilationMode"] = mode.into();
    }
    let (stage, _report) = nts_react::transform::ReactTransform::new(options);
    Ok(source.with_transform(Box::new(stage)))
}

fn dump_layouts(tsconfig: &Utf8Path) -> Result<()> {
    let mut source = frontend_for(tsconfig)?;
    let snapshot = capture_project(&mut source, tsconfig)?;
    if snapshot.has_errors() {
        bail!("the program does not typecheck");
    }
    // The prepared program, not the freshly lowered one. `settle` is where
    // `put_bases_first` runs, so a dump taken before it reports a `BROKEN`
    // relation that no backend ever sees -- an instrument describing a state
    // nothing consumes, which is the failure this file exists to avoid.
    let targets = configured_abis(tsconfig)?;
    let options = hir::Options {
        targets,
        ..hir::Options::new(hir_preparation()?.0, Shape::from_flags().entry_unwind())
    };
    let prepared = hir::prepare_unverified(&snapshot, &options);
    let program = &prepared.program;
    for layout in &program.layouts {
        let ids: Vec<String> = layout.types.iter().map(|ty| format!("{}", ty.0)).collect();
        println!("{} [{}]", layout.name, ids.join(" "));
        for ty in &layout.types {
            println!(
                "  hir-type {}",
                render(&HirType::Managed(ManagedType::Object(*ty)))
            );
        }
        if !layout.interfaces.is_empty() {
            let faces: Vec<String> = layout
                .interfaces
                .iter()
                .map(|face| {
                    program
                        .layouts
                        .iter()
                        .find(|other| other.types.contains(face))
                        .map_or_else(|| format!("{}", face.0), |other| other.name.clone())
                })
                .collect();
            println!("  implements {}", faces.join(" "));
        }
        if let Some(base) = layout.base {
            let named = program
                .layouts
                .iter()
                .find(|other| other.types.contains(&base))
                .map_or("<no layout>", |other| other.name.as_str());
            println!("  base {} -> {named}", base.0);
        }
        for field in &layout.fields {
            println!("  {} : {:?}", field.name, field.ty);
        }
        // One complete name per row: targets can be free functions, and
        // member names such as `set value` can themselves contain spaces.
        for method in layout.methods.iter().flatten() {
            println!("  methods {method}");
        }
    }
    // What an addon would publish, which was invisible until now: an export the
    // wrapper cannot represent is dropped silently, so a missing one costs a
    // test failure naming nothing rather than a diagnostic.
    print_public_api(program);

    // The same question `verify` asks, reported rather than refused.
    for layout in &program.layouts {
        let Some(at) = program.base_layout(layout) else {
            continue;
        };
        let Some(base) = program.layouts.get(at) else {
            continue;
        };
        let prefix = base.fields.len() <= layout.fields.len()
            && base
                .fields
                .iter()
                .zip(&layout.fields)
                .all(|(mine, theirs)| mine.name == theirs.name && mine.ty == theirs.ty);
        if !prefix {
            println!("\nBROKEN {} over {}", layout.name, base.name);
            println!(
                "  base   {}",
                base.fields
                    .iter()
                    .map(|f| f.name.to_string())
                    .collect::<Vec<_>>()
                    .join(" ")
            );
            println!(
                "  layout {}",
                layout
                    .fields
                    .iter()
                    .map(|f| f.name.to_string())
                    .collect::<Vec<_>>()
                    .join(" ")
            );
        }
    }
    Ok(())
}

/// What the analysis proves about every number, before or after preparation.
///
/// `--prepared` is not a display option. The functions a backend compiles are
/// not the functions the lowering produced: `guards` gives a root a `#whole`
/// variant whose parameters are integers, `signatures` narrows them, and every
/// representation decision is made about *those*. Dumping the lowered program
/// reports the facts of a function that is not the one being compiled -- which
/// is how four hypotheses about `utf8Write`'s counter were tested against the
/// wrong `utf8Write`.
///
/// The facts here are the finished program's, not the ones that were available
/// at the moment a decision was made. That is the right question for "could
/// this have been narrowed" and the wrong one for "why was it not", and the
/// difference matters where a pass consumes an analysis it then invalidates.
/// Every function this program refused, by the name a later pass asks with.
///
/// `Program::uncompiled` is the only place a refusal is keyed by a **name**
/// rather than by a span. The napi wrapper reads it to say why an export is
/// missing; nothing else could, because no output mode printed it. That gap
/// was load-bearing: `tooling/conformance/gates.mjs` ranks the roots that
/// declined exports stand behind and could name the root and not its reason, so
/// establishing that `asRequest` is refused as "a generic function no call pins
/// down" meant grepping a module's whole diagnostic stream by hand and matching
/// on a line number.
///
/// The **prepared** program, not the freshly lowered one, for the same reason
/// `emit-c` uses it: a cascade entry — `it calls X, which was refused above` —
/// is written by a pass that runs after lowering, and those are most of the
/// interesting ones. Unverified, because a program that does not verify still
/// has refusals worth reading, and this is a question about the refusals.
///
/// One line per entry, `name<TAB>reason`, because a reason contains commas,
/// backticks and parentheses and a reader is usually a script.
fn dump_refusals(tsconfig: &Utf8Path) -> Result<()> {
    let mut source = frontend_for(tsconfig)?;
    let snapshot = capture_project(&mut source, tsconfig)?;
    if snapshot.has_errors() {
        bail!("the program does not typecheck");
    }
    let targets = configured_abis(tsconfig)?;
    let options = hir::Options {
        targets,
        ..hir::Options::new(hir_preparation()?.0, Shape::from_flags().entry_unwind())
    };
    let prepared = hir::prepare_unverified(&snapshot, &options);
    for (name, why) in prepared
        .program
        .uncompiled
        .iter()
        .map(|entry| (&entry.name, &entry.reason))
    {
        println!("{name}\t{why}");
    }
    Ok(())
}

/// Why `prepare` produced nothing, printed, as the error a command fails
/// with: a strict error is the program's to fix, invalid HIR the compiler's.
fn refused(
    snapshot: &nts_semantic_schema::SemanticSnapshot,
    unprepared: &hir::Unprepared,
) -> anyhow::Error {
    emission::refused(&snapshot.sources, unprepared, &mut EmissionReport::live())
}

/// `nts facts --strict`: what the strict check ([`hir::obligations::check`])
/// says of the program, one error per line.
fn dump_strict(tsconfig: &Utf8Path) -> Result<()> {
    let mut source = frontend_for(tsconfig)?;
    let snapshot = capture_project(&mut source, tsconfig)?;
    report_snapshot_diagnostics(&snapshot)?;
    let mut lowered = hir::lower::lower(&snapshot);
    lowered.program.targets = configured_abis(tsconfig)?;
    let errors = hir::obligations::check(&lowered.program, &lowered.arrivals.at_signature);
    let mut locations = SourceLocations::new(&snapshot.sources);
    for error in &errors {
        println!("{}", locations.diagnostic_line(error));
        for label in &error.labels {
            println!(
                "  {}: {}",
                locations.where_it_is(&label.location),
                label.message
            );
        }
    }
    println!("{} error(s)", errors.len());
    Ok(())
}

/// `nts facts --obligations`: [`hir::obligations::census`] over the lowered
/// program: every store into a slot of a written scalar kind, each judged by
/// local facts only (decision Q2).
fn dump_obligations(tsconfig: &Utf8Path, tsv: bool) -> Result<()> {
    use hir::obligations::{Into, Source, Why};
    let mut source = frontend_for(tsconfig)?;
    let snapshot = capture_project(&mut source, tsconfig)?;
    if snapshot.has_errors() {
        bail!("the program does not typecheck");
    }
    let mut program = hir::lower::lower(&snapshot).program;
    program.targets = configured_abis(tsconfig)?;
    let judged = hir::obligations::census(&program);

    let reasons = |why: &[Why]| -> String {
        why.iter()
            .map(|why| hir::obligations::reason(*why))
            .collect::<Vec<_>>()
            .join("; ")
    };
    let known = |source: &Source| -> String {
        match source {
            Source::Number(facts) => format!(
                "[{}, {}]{}{}",
                render_bound(facts.lo),
                render_bound(facts.hi),
                if facts.whole { " whole" } else { "" },
                if facts.maybe_nan { " nan?" } else { "" },
            ),
            Source::Integer { lo, hi } => format!("an integer {lo}..{hi}"),
            Source::BigInt { lo, hi } => format!("a bigint {lo}n..{hi}n"),
            Source::Bool => "a boolean".to_owned(),
            Source::Absent => "an absence".to_owned(),
            Source::Other => "a value of another type".to_owned(),
        }
    };
    let (mut proven, mut unproven) = (0usize, 0usize);
    let mut locations = SourceLocations::new(&snapshot.sources);
    for one in &judged {
        let obligation = &one.obligation;
        let place = locations.where_it_is(&obligation.location);
        let c_type = hir::native::Type::Scalar(obligation.kind)
            .c_type()
            .into_owned();
        let into = match &obligation.into {
            Into::Parameter { function, position } => format!("{function}#{position}"),
            Into::NativeArgument { function, position } => {
                format!("{function}#{position} (native)")
            }
            Into::NativeStore => "a native store".to_owned(),
            Into::Field { field } => format!("field {field}"),
            Into::Global { global } => format!("global {global}"),
            Into::Return => format!("{}'s result", one.func),
            Into::ReturnElement { position } => {
                format!("element {position} of {}'s result", one.func)
            }
            Into::CallbackReturn { callback } => format!("{callback}'s result (native callback)"),
            Into::Local { local } => format!("local {local}"),
            Into::ClosureArgument { position } => {
                format!("argument #{position} through a function type")
            }
            Into::Assertion => "an `as`".to_owned(),
        };
        let range = obligation
            .range()
            .map_or_else(|| "float".to_owned(), |(lo, hi)| format!("{lo}..{hi}"));
        let verdict = if one.proven() { "proven" } else { "unproven" };
        if one.proven() {
            proven += 1;
        } else {
            unproven += 1;
        }
        if tsv {
            println!(
                "{verdict}\t{place}\t{}\t{into}\t{c_type}\t{range}\t{}\t{}\t{:?}",
                one.func,
                known(&one.source),
                reasons(&one.unproven),
                one.made
            );
        } else {
            println!(
                "{verdict:<9} {place}  {into} ({c_type}, {range}): knows {}, made by {:?}",
                known(&one.source),
                one.made
            );
            if !one.proven() {
                println!("          {}", reasons(&one.unproven));
            }
        }
    }
    if !tsv {
        println!(
            "{} obligation(s): {proven} proven, {unproven} unproven",
            judged.len()
        );
    }
    Ok(())
}

fn dump_facts(tsconfig: &Utf8Path, prepared: bool) -> Result<()> {
    let mut source = frontend_for(tsconfig)?;
    let snapshot = capture_project(&mut source, tsconfig)?;
    if snapshot.has_errors() {
        bail!("the program does not typecheck");
    }

    let program = if prepared {
        hir::prepare(
            &snapshot,
            hir_preparation()?.0,
            Shape::from_flags().entry_unwind(),
        )
        .map_err(|unprepared| refused(&snapshot, &unprepared))?
        .program
    } else {
        hir::lower::lower(&snapshot).program
    };
    // The whole-program analysis, so this reports what the compiler actually
    // knows rather than what one function could work out alone.
    let analyses =
        hir::interprocedural::analyze_program(&program, hir::reachable::Roots::EveryExport);
    for (func, analysis) in program.funcs.iter().zip(&analyses) {
        let numeric: Vec<usize> = (0..func.values.len())
            .filter(|index| matches!(func.values[*index].ty, HirType::Float { .. }))
            .collect();
        let provable = numeric
            .iter()
            .filter(|index| {
                analysis.is_integral_within(
                    hir::ValueId(u32::try_from(**index).unwrap_or(0)),
                    -2_147_483_648.0,
                    2_147_483_647.0,
                )
            })
            .count();

        println!(
            "{} — {provable}/{} numbers provably i32",
            func.name,
            numeric.len()
        );
        for index in numeric {
            let id = hir::ValueId(u32::try_from(index).unwrap_or(0));
            let facts = analysis.get(id);
            let verdict = if analysis.is_integral_within(id, -2_147_483_648.0, 2_147_483_647.0) {
                "i32"
            } else if analysis.is_integral_within(id, facts::SAFE_MIN, facts::SAFE_MAX) {
                "i64"
            } else {
                "f64"
            };
            println!(
                "  %{index:<3} {verdict:<4} [{}, {}]{}{}{}",
                render_bound(facts.lo),
                render_bound(facts.hi),
                if facts.whole { " whole" } else { "" },
                if facts.maybe_nan { " nan?" } else { "" },
                if facts.maybe_negative_zero {
                    " -0?"
                } else {
                    ""
                },
            );
        }
        println!();
    }
    Ok(())
}

fn render_bound(value: f64) -> String {
    if value == f64::INFINITY {
        "+inf".to_owned()
    } else if value == f64::NEG_INFINITY {
        "-inf".to_owned()
    } else {
        format!("{value}")
    }
}

/// A completed capture with checker errors, distinct from a failed capture.
#[derive(Debug)]
struct CompletedFrontendDiagnostics(usize);

impl std::fmt::Display for CompletedFrontendDiagnostics {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(output, "{} type error(s); refusing to proceed", self.0)
    }
}

impl std::error::Error for CompletedFrontendDiagnostics {}

/// Run the complete native frontend against a project and report what it cost.
fn frontend(tsconfig: &Utf8Path) -> Result<()> {
    let mut source = frontend_for(tsconfig)?;

    let snapshot = capture_native_project(&mut source, tsconfig)?;
    let stats = source.stats();

    println!("frontend         tsrs (in process)");
    println!("files            {}", stats.files);
    println!("nodes captured    {}", stats.nodes_captured);
    println!("types resolved   {}", stats.types_resolved);
    println!("  distinct       {}", stats.distinct_types);
    println!("symbols          {}", stats.symbols);
    println!("modules          {}", stats.modules);
    println!("calls resolved   {}", stats.calls_resolved);
    println!("constants folded {}", stats.constants_folded);
    println!("tsconfig.strict {}", snapshot.semantics.strict);
    println!(
        "tsconfig.strictNullChecks {}",
        snapshot.semantics.strict_null_checks
    );
    println!(
        "tsconfig.noImplicitAny {}",
        snapshot.semantics.no_implicit_any
    );
    println!(
        "tsconfig.strictFunctionTypes {}",
        snapshot.semantics.strict_function_types
    );
    println!(
        "tsconfig.strictBindCallApply {}",
        snapshot.semantics.strict_bind_call_apply
    );
    println!(
        "tsconfig.strictPropertyInitialization {}",
        snapshot.semantics.strict_property_initialization
    );
    println!(
        "tsconfig.strictBuiltinIteratorReturn {}",
        snapshot.semantics.strict_builtin_iterator_return
    );
    println!(
        "tsconfig.noImplicitThis {}",
        snapshot.semantics.no_implicit_this
    );
    println!(
        "tsconfig.useUnknownInCatchVariables {}",
        snapshot.semantics.use_unknown_in_catch_variables
    );
    println!("tsconfig.alwaysStrict {}", snapshot.semantics.always_strict);
    println!(
        "tsconfig.noUncheckedIndexedAccess {}",
        snapshot.semantics.no_unchecked_indexed_access
    );
    println!(
        "tsconfig.exactOptionalPropertyTypes {}",
        snapshot.semantics.exact_optional_property_types
    );
    report_graph_health(&stats);
    println!("elapsed          {} ms", stats.elapsed_ms);
    println!("snapshot digest  {}", hex(&snapshot.digest()?));

    // Pure computation over the snapshot — no round trips. Reported always,
    // because the ratio is what says whether a deep pass is worth its cost.
    let reached = reachability::from_exports(&snapshot);
    println!(
        "reachable        {} nodes, {} types of {}",
        reached.nodes.len(),
        reached.types.len(),
        snapshot.types.len(),
    );

    if !snapshot.diagnostics.is_empty() {
        let mut locations = SourceLocations::new(&snapshot.sources);
        println!();
        for diagnostic in &snapshot.diagnostics {
            // `where_it_is`, like every other location this tool prints. This
            // printed the source's URI and `span.start` verbatim -- a raw
            // UTF-16 code-unit offset -- so a checker diagnostic was the one
            // location in the tool a reader could not click and could not
            // compare against `tsc`, and the conformance lane's transport probe
            // had to convert 876 of them by hand. It also missed the rewritten
            // source case, which `where_it_is` answers by mapping back through
            // the transform's own map.
            println!(
                "  {:?} {} {} {}",
                diagnostic.severity,
                diagnostic.code,
                locations.where_it_is(&diagnostic.primary),
                diagnostic.message,
            );
            for label in &diagnostic.labels {
                println!("      {}", label.message);
            }
        }
    }

    // A program that does not typecheck is not a program to compile.
    // Reporting the snapshot and exiting zero would let a backend emit code for
    // it, which is the one outcome nothing downstream can detect.
    if snapshot.has_errors() {
        let errors = snapshot
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == nts_diagnostics::Severity::Error)
            .count();
        return Err(CompletedFrontendDiagnostics(errors).into());
    }

    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// One line per site. `*` marks a verdict that came from another file.
fn list_sites(
    snapshot: &nts_semantic_schema::SemanticSnapshot,
    erasure: &nts_core::erasure::Erasure,
) {
    for site in erasure.sites() {
        let file = snapshot
            .sources
            .get(site.location.file.0 as usize)
            .map_or("?", |source| source.display_path.as_str());
        println!(
            "{:<9} {:<8} {}{}:{} {}.{}{} -- {}",
            site.verdict.as_str(),
            site.checker.as_str(),
            if site.decided_elsewhere { "* " } else { "" },
            file,
            site.location.span.start,
            site.owner,
            site.name,
            if site.in_container { "[]" } else { "" },
            site.because,
        );
    }
    println!();
}

/// Every field access, by what its receiver is typed as.
///
/// The input to the interface-representation decision: broad indirection costs
/// one indirection per field access through an interface receiver, and this says
/// how many that is, in which files, and how much of it a narrower rule could
/// spare.
///
/// **It does not bail when the program fails to typecheck**, unlike `hir`. The
/// sites that motivate the question are in functions the compiler refuses, so a
/// census that stopped at the first error would be blind to its own subject.
fn dump_receivers(args: &[String]) -> Result<()> {
    let tsconfig = project(args)?;
    let per_site = args.iter().any(|arg| arg == "--sites");
    let mut source = frontend_for(&tsconfig)?;
    let snapshot = capture_project(&mut source, &tsconfig)?;
    let census = nts_core::receivers::classify(&snapshot);
    let mut locations = SourceLocations::new(&snapshot.sources);

    // A partial type graph deflates every number below, silently. NTS0002 is the
    // frontend saying its answer is "a wrong one wearing the clothes of an
    // answer", so it goes above the table and not in a footnote.
    for diagnostic in &snapshot.diagnostics {
        if diagnostic.severity == nts_diagnostics::Severity::Warning {
            println!("warning: {}", locations.diagnostic_line(diagnostic));
        }
    }

    println!("unit: one field access -- a place a compiled program computes a field's offset.");
    println!("population: every field access in this program, refused functions included.");
    println!();

    if per_site {
        list_receiver_sites(&census, &mut locations);
    }

    receivers_table(&snapshot, &census);

    receivers_summary(&census);
    Ok(())
}

/// Per-file rows and the totals line.
///
/// Keyed by *file*, because a package roll-up is a presentation choice:
/// `snapshot.modules` is one record per file, and `runtime/node`'s "26 modules"
/// are packages. Rows named after what the snapshot actually has.
fn receivers_table(
    snapshot: &nts_semantic_schema::SemanticSnapshot,
    census: &nts_core::receivers::Census,
) {
    use nts_core::receivers::{Access, Shape};

    let mut by_file: std::collections::BTreeMap<u32, [u32; 4]> = std::collections::BTreeMap::new();
    for site in &census.sites {
        let row = by_file.entry(site.location.file.0).or_default();
        row[match site.access {
            Access::Read => 0,
            Access::Write => 1,
            Access::ReadModifyWrite => 2,
        }] += site.fields;
        if site.shape == Shape::Interface {
            row[3] += site.fields;
        }
    }
    println!(
        "{:<52} {:>6} {:>6} {:>5} {:>7} {:>9}",
        "file", "read", "write", "rmw", "total", "interface"
    );
    for (file, row) in &by_file {
        let path = snapshot
            .sources
            .get(*file as usize)
            .map_or("?", |source| source.display_path.as_str());
        let shown = if path.len() > 52 {
            &path[path.len() - 52..]
        } else {
            path
        };
        println!(
            "{:<52} {:>6} {:>6} {:>5} {:>7} {:>9}",
            shown,
            row[0],
            row[1],
            row[2],
            row[0] + row[1] + row[2],
            row[3]
        );
    }
    println!("{}", "-".repeat(93));

    let total = census.total_fields();
    let interface = census.through_interfaces();
    println!(
        "{:<52} {:>6} {:>6} {:>5} {:>7} {:>9}",
        format!("total, {} files", by_file.len()),
        census
            .sites
            .iter()
            .filter(|s| s.access == Access::Read)
            .map(|s| s.fields)
            .sum::<u32>(),
        census
            .sites
            .iter()
            .filter(|s| s.access == Access::Write)
            .map(|s| s.fields)
            .sum::<u32>(),
        census
            .sites
            .iter()
            .filter(|s| s.access == Access::ReadModifyWrite)
            .map(|s| s.fields)
            .sum::<u32>(),
        total,
        interface
    );
    println!();

    for shape in Shape::ALL {
        let n = census.through(shape);
        if n == 0 {
            continue;
        }
        println!("  {:<13} {n:>7}  receiver", shape.as_str());
    }
    println!();

    // Kept apart from the site total on purpose: one spread is N field reads, so
    // adding it in would mix a site count with a field count.
    if !census.spread_sites.is_empty() {
        let fields: u32 = census.spread_sites.iter().map(|site| site.fields).sum();
        let interface_spreads: u32 = census
            .spread_sites
            .iter()
            .filter(|site| site.shape == Shape::Interface)
            .map(|site| site.fields)
            .sum();
        println!(
            "spread of a value:  {} sites, {fields} field reads ({interface_spreads} through an interface)",
            census.spread_sites.len()
        );
        println!("  a multiplier over a site, not a site: counted here and not above.");
        println!();
    }
}

/// Shapes, the spread multiplier, the exclusions, and the bracket.
fn receivers_summary(census: &nts_core::receivers::Census) {
    let total = census.total_fields();
    let interface = census.through_interfaces();

    let excluded = census.excluded;
    println!(
        "excluded  method or accessor  {:>7}  no storage to make indirect",
        excluded.not_stored
    );
    println!(
        "excluded  index signature     {:>7}  a table: no fixed offset to lose",
        excluded.index_signature
    );
    println!(
        "excluded  not a struct        {:>7}  a primitive, an array, `any`",
        excluded.not_a_struct
    );
    println!(
        "excluded  undeclared member   {:>7}  the type declares no such member",
        excluded.member_not_declared
    );
    println!(
        "excluded  module member       {:>7}  a name resolved at compile time, not a field",
        excluded.module_member
    );
    println!(
        "unmeasured  untyped receiver   {:>7}  no recorded type; see `Excluded::untyped_receiver`",
        excluded.untyped_receiver
    );
    println!(
        "unexamined  interface / class  {:>4} / {:<4} no member list: the lower arm's blind spot",
        excluded.interfaces_unexamined, excluded.classes_unexamined
    );
    println!();

    if interface == 0 {
        println!("no field access in this program reaches an interface receiver.");
        return;
    }

    // The bracket. Neither bound is implementable and the sentence says so,
    // because the number will be quoted without the column headers.
    let spared_most = interface - census.through_implemented();
    let spared_least = interface - census.through_satisfied();
    let share = f64::from(interface) * 100.0 / f64::from(total.max(1));
    let generated = census.generated_fields();
    let narrow_share = f64::from(interface) * 100.0 / f64::from(generated.max(1));
    println!("broad indirection costs {interface} of {total} field accesses ({share:.1}%),");
    // Two denominators, because a library receiver is two different things and
    // this cannot tell which. `Math.PI` reads no slot of ours and dilutes the
    // share; a `PropertyDescriptor` inhabited by a literal we built reads at a
    // fixed offset and belongs in it. The true share is between them.
    println!(
        "or {narrow_share:.1}% of the {generated} through a type this program lays out itself."
    );
    println!(
        "a narrow rule would spare between {spared_least} and {spared_most} of them \
         ({:.0}%-{:.0}%).",
        f64::from(spared_least) * 100.0 / f64::from(interface),
        f64::from(spared_most) * 100.0 / f64::from(interface)
    );
    let sound = census.through_possibly_inhabited();
    println!(
        "a *sound* narrow rule costs {sound}: every interface a class could inhabit by member"
    );
    println!(
        "name, plus the ones nothing could examine. names over-approximate, so that set is safe."
    );
    println!("neither bound is implementable: record 0294 rules that the complete set of classes");
    println!(
        "structurally satisfying each interface is one nobody has. the upper bound reads only"
    );
    println!("heritage clauses and misses a structural satisfier; the lower compares member names");
    println!("and not types. they bracket the argument rather than answering it.");
    println!();
    println!(
        "{} distinct interface members carry those {interface} accesses -- what a repair would",
        census.distinct_interface_members()
    );
    println!("have to cover, as against what the cost is paid on.");
    arm_distribution(census, sound);
}

/// How long the type-test chain would be, where there is one.
///
/// The number the *design* step needs, as against the cost figure above: a chain
/// is code growth proportional to its arms, so "how much does indirection cost"
/// and "is a chain the right mechanism" are two questions and only the first has
/// been answered until now.
///
/// Accesses through a one-arm type are not shown. They are the 3,334 the sound
/// rule already spares -- a row for them would be the largest in the table and
/// would say only that most interfaces are uninhabited, which the line above
/// says already.
fn arm_distribution(census: &nts_core::receivers::Census, sound: u32) {
    let rows = census.arm_histogram();
    if rows.is_empty() {
        println!();
        println!("no interface in this program has a second possible layout: every chain");
        println!("would be one arm, so indirection here would cost a test and answer nothing.");
        return;
    }
    let counted: u32 = rows.iter().map(|(_, fields)| *fields).sum();
    let unknown = census.unexamined_arms();
    println!();
    println!("arms  accesses   how long a type-test chain through that receiver would be");
    for (arms, fields) in &rows {
        let share = f64::from(*fields) * 100.0 / f64::from(counted.max(1));
        let note = if *arms == 1 {
            "  no chain: nothing else can inhabit it"
        } else {
            ""
        };
        println!("{arms:>4}  {fields:>8}   {share:>5.1}%{note}");
    }
    if unknown > 0 {
        println!(
            "   ?  {unknown:>8}           through an interface nothing could examine: one is a              floor, not a count"
        );
    }
    // The rows sum to the sound figure, and saying so is what lets a reader check
    // the table against the sentence above instead of trusting it.
    println!("      {counted:>8}   = the sound rule's {sound}.");
}

/// One line per field access. The detail a reader needs to see the proxies' own
/// mistakes rather than trust their totals.
fn list_receiver_sites(census: &nts_core::receivers::Census, locations: &mut SourceLocations<'_>) {
    for site in census.sites.iter().chain(&census.spread_sites) {
        println!(
            "{:<6} {:<13} {:<13} {:<11} {}  {}.{} through {}{}",
            site.access.as_str(),
            site.shape.as_str(),
            site.form.as_str(),
            match (site.implemented, site.satisfied) {
                (true, _) => "implements",
                (false, true) => "structural",
                (false, false) => "neither",
            },
            locations.where_it_is(&site.location),
            site.owner,
            site.member,
            site.receiver,
            if site.fields == 1 {
                String::new()
            } else {
                format!(" x{}", site.fields)
            },
        );
    }
    println!();
}

/// The `any`/`unknown` classification, as a table.
///
/// Two columns: what the whole-program analysis says, and what each site's own
/// uses say. The difference is what following a value across calls is worth,
/// as a number rather than as an argument.
fn dump_erasure(tsconfig: &Utf8Path, per_site: bool) -> Result<()> {
    use nts_core::erasure::{Checker, Declaration, Verdict};

    let mut source = frontend_for(tsconfig)?;
    let snapshot = capture_project(&mut source, tsconfig)?;
    let erasure = nts_core::erasure::classify(&snapshot);
    // The control. Judging each site by its own uses alone is what a
    // per-signature rule could do; the difference between the two columns is
    // what following the value across calls is worth, as a number.
    let local = nts_core::erasure::classify_as(&snapshot, nts_core::erasure::Analysis::Local);
    if per_site {
        list_sites(&snapshot, &erasure);
    }

    // Split by what sort of declaration it is, because `docs/records/notebooks/any-unknown.md`
    // counts parameters and a total that folded fields in with them would not
    // be the same measurement.
    for checker in [Checker::Any, Checker::Unknown] {
        for declaration in [
            Declaration::Parameter,
            Declaration::Variable,
            Declaration::Property,
        ] {
            let sites: Vec<_> = erasure
                .of(checker)
                .filter(|site| site.declaration == declaration)
                .collect();
            if sites.is_empty() {
                continue;
            }
            println!(
                "{} {}: {}",
                checker.as_str(),
                declaration.as_str(),
                sites.len()
            );
            for verdict in [
                Verdict::Carried,
                Verdict::Tested,
                Verdict::Examined,
                Verdict::Unclear,
            ] {
                let n = sites.iter().filter(|s| s.verdict == verdict).count();
                let held = sites
                    .iter()
                    .filter(|s| s.verdict == verdict && s.in_container)
                    .count();
                let alone = sites
                    .iter()
                    .filter(|s| local.get(s.binding).map(|site| site.verdict) == Some(verdict))
                    .count();
                if n == 0 && alone == 0 {
                    continue;
                }
                println!(
                    "  {:<9} {n:>4}  ({held} in a container)   {alone:>4} without following calls",
                    verdict.as_str()
                );
            }
            let moved = sites
                .iter()
                .filter(|s| local.get(s.binding).map(|site| site.verdict) != Some(s.verdict))
                .count();
            let across = sites.iter().filter(|s| s.decided_elsewhere).count();
            println!(
                "  -> {moved} answered differently once calls are followed, {across} decided by a use in another file"
            );
        }
    }
    if erasure.sites().is_empty() {
        println!("no `any` or `unknown` declarations in this program");
    }
    Ok(())
}

/// Lower a project to HIR and print it.
///
/// A readable dump rather than a debug format: every stage should be
/// inspectable, and the point of this layer is that its decisions are visible.
/// Every module, what it imports, and what its file has at top level.
///
/// Kinds use nts's stable syntax tags. The adapter maps native variants to
/// those tags, so the dump stays comparable when the checker is re-pinned.
fn dump_modules(tsconfig: &Utf8Path) -> Result<()> {
    let mut source = frontend_for(tsconfig)?;
    let snapshot = capture_project(&mut source, tsconfig)?;

    let mut roots: Vec<(u32, usize)> = snapshot
        .modules
        .iter()
        .enumerate()
        .map(|(at, module)| (module.root.0, at))
        .collect();
    roots.sort_unstable();

    for (at, module) in snapshot.modules.iter().enumerate() {
        let name = snapshot
            .sources
            .get(module.file.0 as usize)
            .map_or("?", |file| file.display_path.as_str());
        println!("module {at} {name}  root=n{}", module.root.0);
        let end = roots
            .iter()
            .find(|(root, _)| *root > module.root.0)
            .map_or(u32::MAX, |(root, _)| *root);
        for child in &snapshot.nodes[module.root.0 as usize].children {
            let Some(record) = snapshot.nodes.get(child.0 as usize) else {
                continue;
            };
            if child.0 >= end {
                continue;
            }
            let kinds: Vec<String> = if record.kind == nts_semantic_schema::NodeKind::List {
                record
                    .children
                    .iter()
                    .filter_map(|inner| snapshot.nodes.get(inner.0 as usize))
                    .map(describe_node)
                    .collect()
            } else {
                vec![describe_node(record)]
            };
            for kind in kinds {
                println!("  {kind}");
            }
        }
        // How an import resolves, which is the question the graph turns on: does
        // an imported identifier's symbol name the *import site* or the
        // declaration it refers to? Printed rather than assumed.
        for child in module.root.0..end.min(u32::try_from(snapshot.nodes.len()).unwrap_or(0)) {
            let node = &snapshot.nodes[child as usize];
            if node.kind != nts_semantic_schema::NodeKind::Syntax(273) {
                continue;
            }
            println!("  import at n{child}:");
            let mut stack = vec![nts_semantic_schema::NodeId(child)];
            while let Some(id) = stack.pop() {
                let Some(record) = snapshot.nodes.get(id.0 as usize) else {
                    continue;
                };
                stack.extend(record.children.iter().copied());
                let Some(symbol) = record.symbol else {
                    continue;
                };
                let Some(declared) = snapshot.symbols.get(symbol.0 as usize) else {
                    continue;
                };
                let homes: Vec<String> = declared
                    .declarations
                    .iter()
                    .map(|node| {
                        let owner = roots
                            .iter()
                            .rev()
                            .find(|(root, _)| *root <= node.0)
                            .map_or(usize::MAX, |(_, at)| *at);
                        format!("n{}=module{owner}", node.0)
                    })
                    .collect();
                println!(
                    "    {:?} symbol {} declared at {:?}",
                    record
                        .text
                        .as_ref()
                        .and_then(|text| text.as_utf8())
                        .unwrap_or(""),
                    symbol.0,
                    homes
                );
            }
        }
        println!("  imports: {:?}", module.imports);
    }
    Ok(())
}

/// One node, as `kind <number> "text"`.
fn describe_node(record: &nts_semantic_schema::NodeRecord) -> String {
    let kind = match record.kind {
        nts_semantic_schema::NodeKind::Syntax(kind) => kind.to_string(),
        nts_semantic_schema::NodeKind::List => "list".to_owned(),
    };
    match &record.text {
        Some(text) => format!("kind {kind} {text:?}"),
        None => format!("kind {kind}"),
    }
}

/// Exactly the body bytes printed below, also binding the proof to its CFG.
fn render_function_body(func: &hir::Func) -> String {
    let mut text = String::new();
    for (index, block) in func.blocks.iter().enumerate() {
        let params: Vec<String> = block
            .params
            .iter()
            .map(|p| format!("%{}: {}", p.0, render(&func.value(*p).ty)))
            .collect();
        let label = if params.is_empty() {
            format!("b{index}:")
        } else {
            format!("b{index}({}):", params.join(", "))
        };
        text.push_str(&label);
        text.push('\n');
        for value in &block.ops {
            text.push_str("  ");
            text.push_str(&render_op(value.0 as usize, func.value(*value)));
            text.push('\n');
        }
        text.push_str("  ");
        text.push_str(&render_terminator(&block.terminator));
        text.push('\n');
    }
    text
}

/// One function per header, one block per label, one operation per line.
fn print_program(program: &hir::Program, locations: &mut SourceLocations<'_>) {
    for face in &program.cast_faces {
        println!("cast-face {}", face.0);
    }
    // Final owned proof facts, before function headers: existing readers keep
    // the same function/operation populations. Raw lowering has no contracts.
    let mut body_hashes = std::collections::BTreeMap::new();
    for proof in hir::interface_access::read_contracts(program) {
        let func = &program.funcs[proof.function];
        let body_hash = body_hashes
            .entry(proof.function)
            .or_insert_with(|| {
                nts_build::dependencies::digest(render_function_body(func).as_bytes())
            })
            .clone();
        let dependencies: Vec<_> = proof
            .dependencies
            .iter()
            .map(|at| {
                let dependency = &program.funcs[*at];
                let hash = body_hashes
                    .entry(*at)
                    .or_insert_with(|| {
                        nts_build::dependencies::digest(render_function_body(dependency).as_bytes())
                    })
                    .clone();
                serde_json::json!({"function": dependency.name, "body_sha256": hash})
            })
            .collect();
        let payload = serde_json::json!({
                "version": 1,
                "eager": proof.eager,
                "dependencies": dependencies,
                "body_sha256": body_hash,
                "function": func.name,
                "operation": proof.operation.0,
                "root": proof.root.0,
                "receiver": proof.receiver.0,
                "argument": proof.argument,
                "face": proof.face.0,
                "field": proof.field,
                "member": proof.member,
                "representation": render(&proof.representation),
                "owners": proof.owners.iter().map(|(id, prefix)| serde_json::json!({"id": id.0, "field_prefix": prefix})).collect::<Vec<_>>(),
                "prefix_receivers": proof.prefix_receivers.iter().map(|id| id.0).collect::<Vec<_>>(),
                "other_receivers": proof.other_receivers.iter().map(|id| id.0).collect::<Vec<_>>(),
                "mode": proof.mode,
                "rendered": render_op(proof.operation.0 as usize, func.value(proof.operation)),
            }).to_string();
        println!("field-read-contract {}", hex(payload.as_bytes()));
    }
    for func in &program.funcs {
        let params: Vec<String> = func
            .params
            .iter()
            .map(|p| format!("{}: {}", p.name, render(&p.ty)))
            .collect();
        // **`declare func` for a signature with no body**, because the two read
        // identically otherwise: an abstract declaration's one block is
        // `unreachable`, and so is the body of a function that genuinely ends
        // the program on every path. `Func::abstract_declaration` is the fact --
        // "a backend must not emit a body for one" -- and a reader of this dump
        // had no way to see it.
        //
        // Found from the outside. The conformance lane's phantom detector
        // compares `nts refusals` against the `func` lines here and flagged
        // `Corkable#note`, whose refusal ("a method without a body is not
        // supported") is *honest*: the name is in `funcs` and there is still no
        // body. Their check could only tell the two apart by guessing at a
        // single-`unreachable` block, which is a heuristic about the wrong thing.
        // The extent after the brace, not inside the signature: every reader of
        // this dump matches a prefix (`^(export )?func NAME(`), and two of them
        // are gate steps. Appending keeps those exact while giving a rule the
        // one fact it cannot derive.
        println!(
            "{}{}func {}({}) -> {} {{  @ {}",
            if func.exported { "export " } else { "" },
            if func.abstract_declaration {
                "declare "
            } else {
                ""
            },
            func.name,
            params.join(", "),
            render(&func.return_type),
            locations.where_it_spans(&func.origin.location),
        );
        print!("{}", render_function_body(func));
        println!("}}");
    }
}
/// The functions `--entry name,name` roots the program at.
///
/// Empty means every export, which is what a *library* is. An executable has
/// one entry and so does a benchmark: `tooling/bench` roots at whatever its
/// `case.ts` exports.
///
/// It matters more than a flag usually does. Without it this printed a
/// different program than the benchmark builds -- every export is a root, a
/// root's signature is its published ABI, so nothing narrows. Reading that and
/// concluding the compiler had missed something cost me a whole diagnosis: four
/// conversions around a modulo that the real build does not have.
/// Every name any `--entry` names, in either spelling.
///
/// **There were two parsers and they disagreed.** This one took the first
/// `--entry` and split it on commas; the emitters' took every `--entry` and
/// split nothing. So `--entry a,b` meant two roots to `nts hir` and one root
/// named `"a,b"` to `emit-c` -- a name no function has, which matches nothing,
/// which narrows the program to nothing:
///
///     emit-c --entry published                (kept) onlyPublished published
///     emit-c --entry published,diagnostic     (kept)
///
/// Empty output, exit zero. Reading the two commands' help would not have told
/// you, because each was right about itself.
///
/// So both spellings are accepted everywhere rather than one being declared the
/// winner: each is already in use, neither is wrong, and a flag that silently
/// empties a program is not a thing to leave one more release.
fn entry_names() -> Vec<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .enumerate()
        .filter(|(_, arg)| arg.as_str() == "--entry")
        .filter_map(|(at, _)| args.get(at + 1))
        .flat_map(|names| names.split(','))
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

fn hir_preparation() -> Result<(nts_codegen_common::Backend, hir::Memory)> {
    let arguments: Vec<_> = std::env::args().collect();
    let backend: nts_codegen_common::Backend =
        match arguments.iter().position(|arg| arg == "--backend") {
            Some(at) => arguments
                .get(at + 1)
                .context("--backend requires c, llvm or jvm")?
                .parse()
                .map_err(anyhow::Error::msg)?,
            None => nts_codegen_common::Backend::C,
        };
    Ok((backend, provider_for(backend)?))
}

/// The memory provider a backend prepares with, under the command's flags.
fn provider_for(backend: nts_codegen_common::Backend) -> Result<hir::Memory> {
    Ok(match backend {
        nts_codegen_common::Backend::C | nts_codegen_common::Backend::Llvm => selected_provider(),
        nts_codegen_common::Backend::Jvm => {
            nts_codegen_common::provider::host_gc(backend.name(), rc_requested())
                .map_err(anyhow::Error::msg)?
        }
    })
}

/// The program a backend receives, as `hir --prepared` and `stats` show it:
/// the preparation's header, the prepared program, and the verifier's
/// complaints if it has any. One function, so the two commands cannot describe
/// two different preparations.
fn prepare_for_listing(
    tsconfig: &Utf8Path,
    snapshot: &nts_semantic_schema::SemanticSnapshot,
) -> Result<(String, hir::Prepared, Option<String>)> {
    prepare_as(
        hir_preparation()?,
        tsconfig,
        snapshot,
        ListingObservation::None,
    )
}

#[derive(Clone, Copy)]
enum ListingObservation {
    None,
    Memory,
    Contents,
}

/// [`prepare_for_listing`] for a backend the caller names, which is how
/// `expect-ir` prepares one snapshot for each backend its facts hold on.
fn prepare_as(
    (backend, provider): (nts_codegen_common::Backend, hir::Memory),
    tsconfig: &Utf8Path,
    snapshot: &nts_semantic_schema::SemanticSnapshot,
    observation: ListingObservation,
) -> Result<(String, hir::Prepared, Option<String>)> {
    let header = format!(
        "preparation: backend={} provider={provider:?}",
        backend.name()
    );
    let emission = Emission::from_flags().for_backend(backend.name(), host_os())?;
    let entry = selected_roots(emission.shape);
    // **The foreign table, which this did not pass and every emitter does.**
    // `prepare_unverified` copies `options.foreign` into `program.foreign`,
    // so without it a GIR, Objective-C or COM program printed here is not
    // the program a backend receives -- the listing this command exists to
    // show. `entry_files` is the same omission one field over: it decides
    // whose exports the surface is computed from.
    //
    // **Roots are deliberately still the flags', and that is a known gap
    // rather than an oversight.** `emit` takes them from the config through
    // `configured_surface`, so a project with an `nts.config.ts` is rooted
    // at `EntrySurface` there and at `EveryExport` here -- the Assistant
    // lane measured the cost on React's apps, 3,831 functions against
    // 2,088, an over-report of 18% and 32%, and the GTK lane read a bare
    // `nts hir` as "what the build keeps" and spent an hour on a pruning
    // mechanism that was not there.
    //
    // Sharing `emit_options` outright was tried and is worse: `Shape::from_flags`
    // cannot know a config's product is an executable, so `configured_surface`
    // reaches `configured_product` and bails with `this config declares
    // ["host", "host-llvm"]; name one with --product` -- and `--product` is
    // not plumbed into this path, so there is no way to answer it. Closing
    // the roots half means resolving the config's product here the way
    // `nts build` does, and deriving the shape from it. Until then
    // `hir --prepared --main` gives an app's real roots.
    let (entry_files, configured) = match configured_surface(tsconfig, snapshot, emission)? {
        Some(files) => (files, true),
        None => (nts_frontend_ts::entry_uris(tsconfig, snapshot), false),
    };
    let foreign = foreign_tables(snapshot)?;
    let targets = match emission.product {
        Some(_) => emission.scalar_targets(),
        None => configured_abis(tsconfig)?,
    };
    let options = hir::Options {
        provider,
        foreign: &foreign,
        entry_files: &entry_files,
        targets,
        // Through `selected_roots`, so this prints the program a backend
        // receives rather than a neighbouring one. It did not: the old
        // parser here never appended module initialization, so
        // `hir --prepared --entry published` dropped `module#init` while
        // `emit-c --entry published` kept it. An instrument describing a
        // state nothing consumes is the failure this command exists to
        // avoid, and `named_entry`'s own comment is about what a missing
        // `module#init` costs -- five module-level `const`s left null and a
        // benchmark answering 32768 against node's 10240. And through
        // `product_roots`, the emitters' own, so an addon's `--entry` is open
        // here as it is there.
        roots: emission::product_roots(emission.shape, entry.as_deref(), configured),
        // The loop's checkpoint, as the emitters prepare with it
        // (`Emission::callbacks_checkpoint`): without it a GTK program's
        // suspending bridge is refused here and accepted by `emit-c`.
        callbacks_checkpoint: emission.callbacks_checkpoint(backend),
        provided: emission::provided(backend),
        ..hir::Options::new(backend, emission.shape.entry_unwind())
    };
    // An invalid program is exactly the one worth reading, so the
    // complaints are returned beside the program rather than in its place.
    let raw = hir::RawProgram::lower(snapshot, options.entry_files, options.foreign);
    let preparation = hir::PreparationOptions::from(&options);
    let prepared = match observation {
        ListingObservation::None => raw.into_unverified(&preparation),
        ListingObservation::Memory => raw.into_unverified_with_memory(&preparation),
        ListingObservation::Contents => raw.into_unverified_with_contents(&preparation),
    };
    let invalid = prepared
        .check()
        .err()
        .map(|unprepared| unprepared.render(&snapshot.sources));
    Ok((header, prepared, invalid))
}

/// `nts expect-ir`: every fact the project's own sources state, on every
/// backend it names, against one snapshot (`expect_ir` has the form).
fn check_expectations(tsconfig: &Utf8Path) -> Result<()> {
    let snapshot = typechecked_snapshot(tsconfig)?;
    // The project's own files: a library's or a dependency's comments state
    // nothing about this program.
    let mut expectations = Vec::new();
    for source in &snapshot.sources {
        let path = &source.display_path;
        if !source.uri.starts_with("nts-workspace:")
            || path
                .components()
                .any(|part| part.as_str() == "node_modules")
        {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        expectations.extend(expect_ir::collect(path, &text)?);
    }
    if expectations.is_empty() {
        bail!("no `// expect-ir:` facts in {tsconfig}'s sources: a check of nothing is not a pass");
    }
    // One preparation per backend, shared by every fact that names it.
    let mut programs = Vec::new();
    for backend in expect_ir::backends_named(&expectations) {
        let (_, prepared, invalid) = prepare_as(
            (backend, provider_for(backend)?),
            tsconfig,
            &snapshot,
            ListingObservation::None,
        )?;
        if let Some(invalid) = invalid {
            bail!(
                "the program {} receives does not verify:\n{invalid}",
                backend.name()
            );
        }
        programs.push((backend, prepared));
    }
    // One line for a fact that holds everywhere it is claimed, and one per
    // backend where it does not, so a page of passes stays a page.
    let (mut passed, mut failed) = (0_usize, 0_usize);
    for expectation in &expectations {
        let place = format!("{}:{}", expectation.file, expectation.line);
        let mut wrong = Vec::new();
        for (backend, prepared) in &programs {
            if !expectation.backends.contains(backend) {
                continue;
            }
            match expect_ir::check(&prepared.program, &expectation.fact) {
                expect_ir::Verdict::Pass => {}
                expect_ir::Verdict::Fail(why) => wrong.push(("FAIL", *backend, why)),
                expect_ir::Verdict::Unresolved(why) => wrong.push(("UNRESOLVED", *backend, why)),
            }
        }
        if wrong.is_empty() {
            passed += 1;
            let backends: Vec<&str> = expectation.backends.iter().map(|b| b.name()).collect();
            println!(
                "PASS        {place} {}: {}",
                backends.join(" "),
                expectation.text
            );
            continue;
        }
        failed += 1;
        for (verdict, backend, why) in wrong {
            println!(
                "{verdict:<11} {place} {}: {}\n            {why}",
                backend.name(),
                expectation.text
            );
        }
    }
    println!("expect-ir: {passed} fact(s) hold, {failed} do not");
    if failed > 0 {
        bail!("{failed} expect-ir fact(s) do not hold");
    }
    Ok(())
}

fn bench_workload(args: &[String]) -> Result<()> {
    let [case, project, json] = args else {
        bail!("usage: nts bench-workload <case.ts> <tsconfig.json> --json");
    };
    ensure!(
        json == "--json",
        "usage: nts bench-workload <case.ts> <tsconfig.json> --json"
    );
    let entry = Utf8Path::new(case)
        .canonicalize_utf8()
        .with_context(|| format!("locating benchmark case {case}"))?;
    let directory = entry
        .parent()
        .context("benchmark source has no case directory")?;
    ensure!(
        !nts_bench_workload::is_launch_case(directory),
        "{case}: a launch benchmark runs the whole program"
    );
    let snapshot = nts_bench_workload::capture_snapshot(Utf8Path::new(project))
        .with_context(|| format!("capturing benchmark case {case}"))?;
    let workload = nts_bench_workload::Workload::from_source(&snapshot, &entry)?;
    let numeric = workload
        .numeric()
        .with_context(|| format!("benchmark case {case}"))?;
    println!("{}", serde_json::to_string(numeric)?);
    Ok(())
}

/// The project's snapshot, with its warnings printed, refused if it does not
/// typecheck: what `hir` and `stats` read.
fn typechecked_snapshot(tsconfig: &Utf8Path) -> Result<nts_semantic_schema::SemanticSnapshot> {
    // Call resolution is not optional here: without it a call site has no known
    // target and lowering refuses it.
    let mut source = frontend_for(tsconfig)?;
    let snapshot = capture_project(&mut source, tsconfig)?;
    let mut locations = SourceLocations::new(&snapshot.sources);

    // Warnings are printed whether or not the program typechecks. A partial
    // type graph (NTS0002) makes every refusal below it suspect, so a consumer
    // that showed diagnostics only on error would hide the one diagnostic that
    // explains the others.
    for diagnostic in &snapshot.diagnostics {
        if diagnostic.severity == nts_diagnostics::Severity::Warning {
            println!("warning: {}", locations.diagnostic_line(diagnostic));
        }
    }
    if snapshot.has_errors() {
        for diagnostic in &snapshot.diagnostics {
            println!("{}", locations.diagnostic_line(diagnostic));
        }
        bail!("the program does not typecheck");
    }
    Ok(snapshot)
}

/// `nts stats`: see the command's comment in `main`.
fn dump_stats(tsconfig: &Utf8Path) -> Result<()> {
    let snapshot = typechecked_snapshot(tsconfig)?;
    let (header, prepared, invalid) = prepare_for_listing(tsconfig, &snapshot)?;
    println!("{header}");
    let program = &prepared.program;
    let mut ops = 0usize;
    let mut erases = 0usize;
    let mut unerases = 0usize;
    let mut calls = [0usize; 6];
    let [direct, virtual_calls, typed, uniform, external, native] = &mut calls;
    for func in &program.funcs {
        for id in func.blocks.iter().flat_map(|block| &block.ops) {
            ops += 1;
            match &func.values[id.0 as usize].kind {
                OpKind::Erase { .. } => erases += 1,
                OpKind::Unerase { .. } => unerases += 1,
                OpKind::Call { callee, .. } => match callee {
                    hir::Callee::Direct(_) => *direct += 1,
                    hir::Callee::Virtual { .. } => *virtual_calls += 1,
                    hir::Callee::Closure { slot } if Some(*slot) == program.closure_slot => {
                        *typed += 1;
                    }
                    hir::Callee::Closure { .. } => *uniform += 1,
                    hir::Callee::External(_) => *external += 1,
                    hir::Callee::Native(_) => *native += 1,
                },
                _ => {}
            }
        }
    }
    let rows: [(&str, usize); 25] = [
        ("verified", usize::from(invalid.is_none())),
        ("functions", program.funcs.len()),
        ("layouts", program.layouts.len()),
        ("ops", ops),
        ("refused", prepared.diagnostics.len()),
        ("pruned", prepared.pruned),
        ("specialized", prepared.specialized),
        ("conversions", prepared.conversions),
        ("checks_removed", prepared.checks_removed),
        ("checks_kept", prepared.checks_kept),
        ("erased_reads_answered", prepared.erased_reads_answered),
        ("narrowed", prepared.narrowed),
        ("cloned", prepared.cloned),
        ("copied", prepared.copied),
        ("devirtualized", prepared.devirtualized),
        ("framed", prepared.framed),
        ("simplified", prepared.simplified),
        ("erases", erases),
        ("unerases", unerases),
        ("calls.direct", calls[0]),
        ("calls.virtual", calls[1]),
        ("calls.closure.typed", calls[2]),
        ("calls.closure.uniform", calls[3]),
        ("calls.external", calls[4] + calls[5]),
        ("typed_signatures", program.typed_signatures.len()),
    ];
    for (key, value) in rows {
        println!("{key} {value}");
    }
    println!(
        "accumulators.candidates {}",
        prepared.accumulators.sites.len()
    );
    println!("accumulators.rewritten {}", prepared.accumulators.rewritten);
    println!("accumulators.visits {}", prepared.accumulators.visits);
    println!(
        "accumulators.budget_exhaustions {}",
        prepared.accumulators.budget_exhaustions
    );
    // Counting only where the provider counts: a zero would read as "no
    // retains were needed" on a program that was never asked.
    if matches!(program.provider, hir::Memory::ReferenceCounting) {
        let counting = &prepared.counting;
        println!("rc.retains {}", counting.retains);
        println!("rc.releases {}", counting.releases);
        println!("rc.moves {}", counting.moves);
        println!(
            "rc.move_budget_exhaustions {}",
            counting.move_budget_exhaustions
        );
        println!("rc.borrows {}", counting.borrows);
        println!("contents.visits {}", prepared.contents.visits);
        println!(
            "contents.budget_exhaustions {}",
            prepared.contents.budget_exhaustions
        );
        println!("contents.reads {}", prepared.contents.reads.len());
        println!("contents.elisions {}", prepared.contents.elisions.len());
        let regions = &prepared.regions;
        println!("regions.candidates {}", regions.candidates);
        println!("regions.sites {}", regions.sites);
        println!("regions.raising {}", regions.raising);
    }
    if let Some(invalid) = invalid {
        eprintln!("{invalid}");
    }
    Ok(())
}

/// `nts regions`: see the command's comment in `main`.
/// What `nts regions` prints: the listing, or one versioned JSON projection
/// of the stage-2 memory report.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MemoryView {
    Listing,
    Census,
    Comparison,
}

fn dump_regions(tsconfig: &Utf8Path, view: MemoryView) -> Result<()> {
    let snapshot = typechecked_snapshot(tsconfig)?;
    let mut locations = SourceLocations::new(&snapshot.sources);
    let (header, prepared, invalid) = prepare_as(
        hir_preparation()?,
        tsconfig,
        &snapshot,
        ListingObservation::Memory,
    )?;
    if view != MemoryView::Listing {
        if let Some(invalid) = invalid {
            bail!("the prepared program does not verify:\n{invalid}");
        }
        let memory = prepared.memory.as_ref().with_context(|| {
            format!(
                "{} is unavailable for the host-GC provider; select --backend c or llvm",
                if view == MemoryView::Census {
                    "memory census"
                } else {
                    "placement comparison"
                }
            )
        })?;
        let projection = if view == MemoryView::Census {
            serde_json::to_value(memory.census())?
        } else {
            serde_json::to_value(memory.comparison())?
        };
        println!(
            "{}",
            serde_json::to_string(&memory_manifest(
                &header,
                &snapshot.sources,
                &prepared.program,
                if view == MemoryView::Census {
                    "census"
                } else {
                    "comparison"
                },
                projection,
            ))?
        );
        return Ok(());
    }
    println!("{header}");
    if let Some(memory) = &prepared.memory {
        print!("{}", memory.render());
    }
    if !matches!(prepared.program.provider, hir::Memory::ReferenceCounting) {
        println!("regions are for the counting provider: pass --rc");
        return Ok(());
    }
    let regions = &prepared.regions;
    println!(
        "{} candidate(s), {} site(s), {} of them raising",
        regions.candidates, regions.sites, regions.raising
    );
    let mut reasons: Vec<(&String, &usize)> = regions.refused.iter().collect();
    reasons.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    for (reason, count) in reasons {
        println!("  {count:>5}  {reason}");
    }
    for call in &regions.calls {
        match &call.verdict {
            Ok(()) => println!("site     {} -> {}", call.caller, call.callee),
            Err(refusal) => println!(
                "refused  {} -> {}: {} (in {})",
                call.caller, call.callee, refusal.reason, refusal.function
            ),
        }
    }
    println!(
        "{} allocation/storage candidate(s), {} operation visit(s)",
        regions.placement.sites.len(),
        regions.placement.visits
    );
    for site in &regions.placement.sites {
        let function = &prepared.program.funcs[site.at.function].name;
        let verdict = match &site.placement {
            hir::regions::placement::Placement::Unknown(reason) => {
                format!("owner unselected; Unknown({})", reason.reason())
            }
            hir::regions::placement::Placement::ResetCohort(owner) => {
                format!("ResetCohort({owner:?})")
            }
            hir::regions::placement::Placement::Young { last_drops } => {
                format!("Young({last_drops:?})")
            }
        };
        println!(
            "placement {function} %{} {} @ {}: {verdict}",
            site.at.value.0,
            site.storage.name(),
            locations.where_it_spans(&site.origin.location),
        );
    }
    if let Some(invalid) = invalid {
        eprintln!("{invalid}");
    }
    Ok(())
}

fn memory_manifest(
    header: &str,
    sources: &[nts_diagnostics::SourceFile],
    program: &hir::Program,
    key: &str,
    projection: serde_json::Value,
) -> serde_json::Value {
    let sources: Vec<_> = sources
        .iter()
        .enumerate()
        .map(|(id, source)| {
            serde_json::json!({"id": id, "uri": source.uri, "digest": source.digest.0})
        })
        .collect();
    let mut manifest = serde_json::json!({
        "preparation": header,
        "sources": sources,
        "uncompiled_functions": program.uncompiled.len(),
    });
    manifest[key] = projection;
    manifest
}

fn dump_hir(tsconfig: &Utf8Path) -> Result<()> {
    let snapshot = typechecked_snapshot(tsconfig)?;
    let mut locations = SourceLocations::new(&snapshot.sources);

    // `--prepared` shows the program the backend actually receives, which is
    // where every pass's output can be read at once; `--rc` adds the counting.
    // Raw lowering stays the default because it is what maps onto the source.
    let want_passes = std::env::args().any(|arg| arg == "--prepared" || arg == "--rc");
    let (program, diagnostics) = if want_passes {
        let (header, prepared, invalid) = prepare_for_listing(tsconfig, &snapshot)?;
        println!("{header}");
        println!(
            "// slot-versions: original={} duplicated={} versions={}",
            prepared.slot_versions.original_ops,
            prepared.slot_versions.duplicated_ops,
            prepared.slot_versions.versions.len()
        );
        for version in &prepared.slot_versions.versions {
            println!(
                "// slot-version {} -> {} duplicated={} removed={}",
                version.original, version.entry, version.duplicated, version.removed
            );
        }
        for function in &prepared.slot_versions.capped {
            println!("// slot-version cap: {function}");
        }
        for reason in &prepared.slot_versions.exhausted {
            println!("// slot-version exhausted: {reason}");
        }
        print_entry_decisions(
            &prepared,
            std::env::args().any(|arg| arg == "--entry-decisions"),
        );
        print_contents(&prepared.contents, &mut locations);
        println!(
            "// accumulators: {} candidate(s), {} wrapping rewrite(s), {} operation visit(s), {} budget exhaustion(s)",
            prepared.accumulators.sites.len(),
            prepared.accumulators.rewritten,
            prepared.accumulators.visits,
            prepared.accumulators.budget_exhaustions,
        );
        for site in &prepared.accumulators.sites {
            println!(
                "// accumulator {} %{} @ {}: {}",
                site.function,
                site.sink.0,
                locations.where_it_spans(&site.origin.location),
                site.decision.reason(),
            );
        }
        if let Some(invalid) = invalid {
            eprintln!("{invalid}");
        }
        (prepared.program, prepared.diagnostics)
    } else {
        let mut lowered = hir::lower::lower(&snapshot);
        lowered.diagnostics.extend(lowered.rejected);
        (lowered.program, lowered.diagnostics)
    };
    print_program(&program, &mut locations);

    for diagnostic in &diagnostics {
        // With its location. A refusal without one is a scavenger hunt, and
        // `where_it_is` already existed for the other subcommands.
        println!(
            "  -- {} {} {}",
            locations.where_it_is(&diagnostic.primary),
            diagnostic.code,
            diagnostic.message
        );
    }
    println!(
        "\n{} function(s), {}",
        program.funcs.len(),
        if diagnostics.is_empty() {
            "nothing refused".to_owned()
        } else {
            format!("{} construct(s) refused", diagnostics.len())
        },
    );
    // And whether that number means anything. Lowering is not emitting: a
    // function can lower with no diagnostic and still be rejected before the
    // backend, and a count of the first read as a count of the second for as
    // long as nobody asked.
    //
    // The *prepared* program, not this one. Verifying the raw lowering reports
    // 280 problems in the node profile and almost none of them are real --
    // reachability pruning drops the functions with missing callees and `dce`
    // drops the dead blocks, so what matters is what survives the passes.
    if !want_passes {
        match hir::prepare(
            &snapshot,
            hir_preparation()?.0,
            Shape::from_flags().entry_unwind(),
        ) {
            // The count is what *reachability pruning* left, which is a
            // different question from how much lowered -- so it is labelled as
            // one rather than offered as a second headline.
            Ok(prepared) => println!(
                "  all of it verifies ({} after pruning unreachable functions)",
                prepared.program.funcs.len()
            ),
            Err(unprepared) => {
                println!("  the prepared program is refused:");
                for line in unprepared.render(&snapshot.sources).lines().take(10) {
                    println!("    {line}");
                }
            }
        }
    }
    Ok(())
}

fn print_entry_decisions(prepared: &hir::Prepared, requested: bool) {
    if !requested {
        return;
    }
    let retained: std::collections::HashSet<_> = prepared
        .program
        .funcs
        .iter()
        .map(|func| func.name.as_str())
        .collect();
    for decision in prepared
        .entry_decisions
        .iter()
        .filter(|decision| retained.contains(decision.function.as_str()))
    {
        println!(
            "entry-decision {}",
            serde_json::json!({
                "function": decision.function,
                "decision": decision.kind.as_str(),
                "reason": decision.reason,
            })
        );
    }
}

fn print_contents(report: &hir::contents::Report, locations: &mut SourceLocations<'_>) {
    println!(
        "// contents: {} read(s), {} inert cleanup elision(s), {} operation visit(s), {} budget exhaustion(s)",
        report.reads.len(),
        report.elisions.len(),
        report.visits,
        report.budget_exhaustions
    );
    for read in &report.reads {
        println!(
            "// contents {} %{} @ {}: {}",
            read.function,
            read.value.0,
            locations.where_it_spans(&read.origin.location),
            read.fact
        );
    }
}

fn render(ty: &HirType) -> String {
    match ty {
        HirType::PossiblyUndefined(payload) => format!("possibly-undefined<{}>", render(payload)),
        HirType::NativePointer(name) => format!("native<{name}>"),
        HirType::Void => "void".to_owned(),
        HirType::Never => "never".to_owned(),
        HirType::Bool => "bool".to_owned(),
        HirType::Erased => "erased".to_owned(),
        HirType::BigInt => "bigint".to_owned(),
        HirType::Int { bits, signed } => format!("{}{bits}", if *signed { 'i' } else { 'u' }),
        HirType::Float { bits } => format!("f{bits}"),
        HirType::Managed(ManagedType::String) => "managed<str>".to_owned(),
        HirType::Managed(ManagedType::Template) => "managed<template>".to_owned(),
        HirType::Managed(ManagedType::BoxedBigInt) => "managed<bigint-box>".to_owned(),
        HirType::Managed(ManagedType::Symbol) => "managed<sym>".to_owned(),
        HirType::Managed(ManagedType::Date) => "managed<date>".to_owned(),
        HirType::Managed(ManagedType::RegExp) => "managed<regexp>".to_owned(),
        HirType::Managed(ManagedType::Region) => "managed<region>".to_owned(),
        HirType::Managed(ManagedType::Buffer) => "managed<buffer>".to_owned(),
        HirType::Managed(ManagedType::View(element)) => {
            format!("managed<view<{}>>", render(element))
        }
        HirType::Managed(ManagedType::DataView) => "managed<dataview>".to_owned(),
        HirType::Managed(ManagedType::AnyView) => "managed<anyview>".to_owned(),
        // Provided error instances have synthetic ids, but are ordinary
        // objects. Keep the full id so listings join them to their layouts.
        HirType::Managed(ManagedType::Object(id)) if nts_core::hir::is_provided_error_type(*id) => {
            format!("managed<obj#{}>", id.0)
        }
        // Named by the part of the synthetic space it is in. Every one of them
        // printed as `closure#N` before, which is the one thing an `async`
        // frame and a generator's frame are not -- and this dump is where a
        // frame is looked at.
        HirType::Managed(ManagedType::Object(id))
            if id.0 >= nts_core::hir::SYNTHETIC_TYPE_FLOOR =>
        {
            let (what, base) = if nts_core::hir::is_closure_type(*id) {
                ("closure", nts_core::hir::SYNTHETIC_CLOSURES)
            } else if id.0 >= nts_core::hir::SYNTHETIC_GENERATOR_FRAMES {
                ("generator", nts_core::hir::SYNTHETIC_GENERATOR_FRAMES)
            } else if id.0 >= nts_core::hir::SYNTHETIC_FRAMES {
                ("frame", nts_core::hir::SYNTHETIC_FRAMES)
            } else {
                ("cell", nts_core::hir::SYNTHETIC_CELLS)
            };
            format!("managed<{what}#{}>", id.0 - base)
        }
        HirType::Managed(ManagedType::Object(id)) => format!("managed<obj#{}>", id.0),
        HirType::Managed(ManagedType::Array(element)) => {
            format!("managed<[{}]>", render(element))
        }
        HirType::Managed(ManagedType::Promise(payload)) => {
            format!("managed<promise<{}>>", render(payload))
        }
        HirType::Managed(ManagedType::Table(key, value)) => {
            format!("managed<table<{}, {}>>", render(key), render(value))
        }
        HirType::Managed(ManagedType::Map(key, value)) => {
            format!("managed<map<{}, {}>>", render(key), render(value))
        }
        HirType::Managed(ManagedType::Set(element)) => {
            format!("managed<set<{}>>", render(element))
        }
    }
}

#[cfg(test)]
mod rendering_tests {
    use super::{HirType, ManagedType, render};

    #[test]
    fn provided_error_instances_render_as_objects() {
        for index in 0..nts_core::hir::PROVIDED_ERROR_NAMES.len() {
            let id = nts_core::hir::provided_error_type(index);
            assert_eq!(
                render(&HirType::Managed(ManagedType::Object(id))),
                format!("managed<obj#{}>", id.0),
            );
        }
    }
}

/// How a call names what it is calling, and what to call the operation.
fn render_callee(
    callee: &nts_core::hir::Callee,
    args: &[nts_core::hir::ValueId],
) -> (String, String) {
    match callee {
        nts_core::hir::Callee::Direct(name) => ("call".to_owned(), name.clone()),
        nts_core::hir::Callee::External(name) => ("call.extern".to_owned(), name.clone()),
        // With the contract each parameter carries, because a contract that
        // cannot be read off the HIR cannot be checked to have survived it.
        // `escape.rs` consults exactly this, and until it was printed the only
        // way to see whether a pass had preserved it was to read the pass.
        //
        // `Unknown` is a dot rather than a word: it is the absence of a claim,
        // it is the common case, and spelling it out would bury the arguments
        // that do carry one under the ones that do not.
        nts_core::hir::Callee::Native(target) => {
            let contract: String = target
                .retention
                .iter()
                .map(|kept| match kept {
                    nts_core::hir::native::Retention::NotRetained => '-',
                    nts_core::hir::native::Retention::Unknown => '.',
                })
                .collect();
            let name = if contract.contains('-') {
                format!("{} [{contract}]", target.name)
            } else {
                target.name.clone()
            };
            ("call.native".to_owned(), name)
        }
        nts_core::hir::Callee::Virtual { slot, declared } => {
            (format!("call.virtual[{slot}]"), declared.clone())
        }
        // The receiver *is* the name: a closure call has no declaration to point
        // at, only the value holding the code.
        nts_core::hir::Callee::Closure { slot } => (
            format!("call.closure[{slot}]"),
            args.first()
                .map_or_else(String::new, |a| format!("%{}", a.0)),
        ),
    }
}

/// A call, with where its result lives when that is not the heap.
/// `retain` and `release`, which differ only in the verb.
fn render_refcount(kind: &OpKind, object: nts_core::hir::ValueId) -> String {
    let verb = if matches!(kind, OpKind::Retain(_)) {
        "retain"
    } else {
        "release"
    };
    format!("{verb} %{}", object.0)
}

/// The four constants, which differ only in how the value is spelled.
fn render_constant(index: usize, ty: &str, kind: &OpKind) -> String {
    let value = match kind {
        OpKind::ConstInt(v) => v.to_string(),
        OpKind::ConstFloat(v) => v.to_string(),
        OpKind::DispatchSlot(slot) => format!("dispatch.slot[{slot}]"),
        OpKind::ConstBool(v) => v.to_string(),
        OpKind::ConstString(v) => format!("{v:?}"),
        OpKind::ConstTemplate { site, cooked } => format!("template#{site} {cooked:?}"),
        OpKind::ConstNull => "null".to_owned(),
        OpKind::ConstUndefined => "undefined".to_owned(),
        // A constant with an address: the one instance of a named function's
        // closure. Nullary like the rest, which is why it renders here.
        OpKind::ClosureStatic => "closure.static".to_owned(),
        // Named by the function it bridges rather than by the closure value, so
        // reading the dump answers "which function does C get" without first
        // resolving a layout by hand.
        OpKind::NativeBridge {
            closure,
            signature,
            context,
            once,
            bridging,
        } => {
            let with = if *context { " with context" } else { "" };
            let once = if *once { ", once" } else { "" };
            format!(
                "bridge %{} as {}{with}{once}{}",
                closure.0,
                signature.name,
                bridging_note(bridging)
            )
        }
        OpKind::NativeBlock {
            invoke,
            context,
            signature,
        } => {
            format!(
                "block %{} with %{} as {}",
                invoke.0, context.0, signature.name
            )
        }
        _ => unreachable!("only the constants reach here"),
    };
    format!("%{index} = const {value} : {ty}")
}

/// Indexing an array, both directions.
///
/// `unchecked` is printed rather than omitted: it is the bound check the
/// analysis proved unnecessary, and a dump that did not say so would make an
/// elided check look like one that was never there.
fn render_element(index: usize, ty: &str, kind: &OpKind) -> String {
    match kind {
        OpKind::ArrayGet {
            array,
            index: at,
            checked,
        } => format!(
            "%{index} = array.get{} %{}[%{}] : {ty}",
            if *checked { "" } else { " unchecked" },
            array.0,
            at.0
        ),
        OpKind::ArraySet {
            array,
            index: at,
            value,
            checked,
        } => format!(
            "array.set{} %{}[%{}] = %{}",
            if *checked { "" } else { " unchecked" },
            array.0,
            at.0,
            value.0
        ),
        _ => unreachable!("only the two indexing operations reach here"),
    }
}

/// The three erasure operations, which differ only in their verb.
fn render_erasure(index: usize, ty: &str, kind: &OpKind, value: nts_core::hir::ValueId) -> String {
    let verb = match kind {
        // The absence is printed with the name, because two erases of one type
        // differ only in it and a dump that omitted it could not show which.
        OpKind::Erase {
            absent: nts_core::hir::Absent::Null,
            ..
        } => "erase.or.null",
        OpKind::Erase {
            absent: nts_core::hir::Absent::Undefined,
            ..
        } => "erase.or.undefined",
        OpKind::Erase { .. } => "erase",
        OpKind::TagOf { .. } => "tag.of",
        _ => "unerase",
    };
    let mut rendered = format!("%{index} = {verb} %{} : {ty}", value.0);
    if let OpKind::Unerase {
        failure: Some(reason),
        ..
    } = kind
    {
        let _ = write!(rendered, "\n  ; mismatch {reason:?}");
    }
    rendered
}

fn render_call(
    index: usize,
    ty: &str,
    callee: &nts_core::hir::Callee,
    args: &[nts_core::hir::ValueId],
    frame: Option<u32>,
) -> String {
    let rendered: Vec<String> = args.iter().map(|a| format!("%{}", a.0)).collect();
    let (kind, name) = render_callee(callee, args);
    let at = frame.map_or_else(String::new, |units| format!(" frame[{units}]"));
    format!(
        "%{index} = {kind} {name}({}){at} : {ty}",
        rendered.join(", ")
    )
}

/// The two operations an `async` function is made of, printed.
///
/// `await` is what the lowering emits and `suspend` is what `hir::suspend`
/// turns it into, so seeing which one a dump contains says which side of that
/// pass you are looking at.
fn suspension(index: usize, op: &nts_core::hir::Op) -> String {
    let ty = render(&op.ty);
    match &op.kind {
        OpKind::Await {
            promise,
            rejects_to,
        } => {
            // The rejection edge is printed, because an `await` inside a `try`
            // and one outside it are the same three characters otherwise and
            // the difference is the whole feature.
            let caught = rejects_to.as_ref().map_or_else(String::new, |it| {
                let args: Vec<String> = it.args.iter().map(|a| format!("%{}", a.0)).collect();
                format!(" rejects to b{}({})", it.handler.0, args.join(", "))
            });
            format!("%{index} = await %{} : {ty}{caught}", promise.0)
        }
        OpKind::Yield { value } => format!("yield %{}", value.0),
        OpKind::Suspend {
            promise,
            frame,
            resume,
        } => match promise {
            Some(promise) => format!("suspend %{} -> {resume}(%{})", promise.0, frame.0),
            None => format!("suspend -> {resume}(%{})", frame.0),
        },
        _ => unreachable!("only reached for the suspension pair"),
    }
}

/// A shared field read, with its arms spelled out.
///
/// The arms are printed because they are the op's content: a reader checking
/// that the lowering established the precondition needs to see *which* types it
/// claimed agree, and a backend that emits a test chain walks exactly this list
/// in exactly this order.
fn render_shared_field(
    index: usize,
    value: nts_core::hir::ValueId,
    arms: &[nts_semantic_schema::TypeId],
    field: u32,
    ty: &str,
) -> String {
    let arms = arms
        .iter()
        .map(|arm| format!("obj{}", arm.0))
        .collect::<Vec<_>>()
        .join(" | ");
    format!(
        "%{index} = field.get.shared %{}.{field} over {arms} : {ty}",
        value.0
    )
}

/// An open read's arms, each with **its own** index.
///
/// Spelled `obj4.0 | obj9.2` rather than one index after the receiver, because
/// that difference is the whole op: a reader who sees one number has been told
/// the arms agree, and here they do not.
fn render_arms(arms: &[nts_core::hir::FieldArm]) -> String {
    arms.iter()
        .map(|arm| format!("obj{}.{}", arm.ty.0, arm.field))
        .collect::<Vec<_>>()
        .join(" | ")
}

#[allow(clippy::too_many_lines)] // One exhaustive HIR rendering dispatch.
fn render_op(index: usize, op: &nts_core::hir::Op) -> String {
    let ty = render(&op.ty);
    match &op.kind {
        OpKind::RegExpMatcher(matcher) => format!(
            "%{index} = regexp.matcher {:?}, flags {}, {} continuations : {ty}",
            matcher.source,
            matcher.flags,
            matcher.steps.len()
        ),
        OpKind::Validation(witness) => {
            format!("%{index} = validation {witness:?} : {ty}")
        }
        OpKind::Optional { defined, payload } => {
            format!("%{index} = optional %{}, %{} : {ty}", defined.0, payload.0)
        }
        OpKind::OptionalDefined(value) => {
            format!("%{index} = optional.defined %{} : {ty}", value.0)
        }
        OpKind::OptionalPayload(value) => {
            format!("%{index} = optional.payload %{} : {ty}", value.0)
        }
        OpKind::ConstHandle(bits) => format!("%{index} = const.handle {bits} : {ty}"),
        OpKind::NativeLoad {
            pointer,
            index: offset,
        } => format!(
            "%{index} = native.load %{}[%{}] : {ty}",
            pointer.0, offset.0
        ),
        OpKind::NativeLocal { count } => format!("%{index} = native.local {count} : {ty}"),
        // The storage and not a byte count: the count is the target's.
        OpKind::NativeSizeOf(storage) => {
            format!("%{index} = native.sizeof {} : {ty}", storage.c_type())
        }
        OpKind::ObjcClass { name, .. } => format!("%{index} = objc.class {name} : {ty}"),
        OpKind::ObjcSelector { name } => format!("%{index} = objc.selector {name} : {ty}"),
        OpKind::NativeMalloc { bytes } => format!("%{index} = native.malloc %{} : {ty}", bytes.0),
        OpKind::NativeFree { pointer } => format!("native.free %{}", pointer.0),
        OpKind::NativePointerBits { pointer } => {
            format!("%{index} = native.bits %{} : {ty}", pointer.0)
        }
        OpKind::NativeStringView { string } => {
            format!("%{index} = native.string.view %{} : {ty}", string.0)
        }
        OpKind::PromiseSubscribe {
            promise,
            reaction,
            slot,
        } => {
            format!(
                "promise.subscribe %{} <- %{}[{slot}]",
                promise.0, reaction.0
            )
        }
        OpKind::NativeCopy {
            destination,
            source,
        } => {
            format!("native.copy %{} <- %{}", destination.0, source.0)
        }
        OpKind::NativeBridge {
            closure,
            signature,
            context,
            once,
            bridging,
        } => {
            let with = if *context { " with context" } else { "" };
            let once = if *once { ", once" } else { "" };
            format!(
                "%{index} = native.bridge %{} as {}{with}{once}{} : {ty}",
                closure.0,
                signature.name,
                bridging_note(bridging)
            )
        }
        OpKind::NativeBlock {
            invoke,
            context,
            signature,
        } => {
            format!(
                "%{index} = native.block %{} with %{} as {} : {ty}",
                invoke.0, context.0, signature.name
            )
        }
        OpKind::DelegateInvoke { signature } => format!(
            "%{index} = native.delegate.invoke {} : {ty}",
            signature.name
        ),
        OpKind::NativeIndexAddress {
            pointer,
            index: offset,
        } => format!(
            "%{index} = native.index.addr %{}[%{}] : {ty}",
            pointer.0, offset.0
        ),
        OpKind::NativeFieldAddress { pointer, field } => {
            format!("%{index} = native.field.addr %{}.{field} : {ty}", pointer.0)
        }
        OpKind::NativeBitLoad { pointer, field } => {
            format!("%{index} = native.bit.load %{}.{field} : {ty}", pointer.0)
        }
        OpKind::NativeBitStore {
            pointer,
            field,
            value,
        } => format!("native.bit.store %{}.{field} = %{}", pointer.0, value.0),
        OpKind::NativeStore {
            pointer,
            index,
            value,
        } => format!("native.store %{}[%{}], %{}", pointer.0, index.0, value.0),
        OpKind::Param(n) => format!("%{index} = param {n} : {ty}"),
        OpKind::BlockParam(n) => format!("%{index} = blockparam {n} : {ty}"),
        OpKind::Provided(helper) => format!("%{index} = provided {helper} : {ty}"),
        OpKind::ConstInt(_)
        | OpKind::ConstFloat(_)
        | OpKind::DispatchSlot(_)
        | OpKind::ConstBool(_)
        | OpKind::ConstString(_)
        | OpKind::ConstTemplate { .. }
        | OpKind::ConstNull
        | OpKind::ConstUndefined
        | OpKind::ClosureStatic => render_constant(index, &ty, &op.kind),
        OpKind::InstanceOf {
            value,
            classes,
            by_layout,
        } => format!(
            "%{index} = instanceof %{} against {} class(es){} : {ty}",
            value.0,
            classes.len(),
            if *by_layout { " by layout" } else { "" }
        ),
        OpKind::ViewOfClass { view, class } => {
            format!("view.class %{} as obj#{}", view.0, class.0)
        }
        OpKind::Erase { value, .. } | OpKind::TagOf { value } | OpKind::Unerase { value, .. } => {
            render_erasure(index, &ty, &op.kind, *value)
        }
        OpKind::Binary { op: bin, lhs, rhs } => {
            format!(
                "%{index} = {} %{}, %{} : {ty}",
                render_bin(*bin),
                lhs.0,
                rhs.0
            )
        }
        OpKind::Convert(operand) => format!("%{index} = convert %{} : {ty}", operand.0),
        OpKind::FieldView {
            value,
            source,
            face,
        } => format!(
            "%{index} = field.view %{} obj#{} -> obj#{} : {ty}",
            value.0, source.0, face.0
        ),
        OpKind::ArrayNew { length, fill } => {
            // Printed, because "not zeroed" and "never seen with a hole" are
            // claims about what the rest of the function does and are worth
            // being able to read back.
            let fill = match fill {
                ArrayFill::Holes => "",
                ArrayFill::Filled => " filled",
                ArrayFill::Uninitialized => " uninitialized",
            };
            format!("%{index} = array.new{fill} %{} : {ty}", length.0)
        }
        OpKind::Length(array) => format!("%{index} = array.len %{} : {ty}", array.0),
        OpKind::StringFragment { input, format } => {
            format!("%{index} = str.fragment {format:?} %{} : {ty}", input.0)
        }
        OpKind::ConcatParts(parts) => {
            let inputs: Vec<_> = parts.iter().map(|value| format!("%{}", value.0)).collect();
            format!("%{index} = str.concat.parts {} : {ty}", inputs.join(", "))
        }
        OpKind::StringUnitAt {
            string,
            index: at,
            checked,
        } => format!(
            "%{index} = str.unit{} %{}[%{}] : {ty}",
            if *checked { "" } else { " unchecked" },
            string.0,
            at.0
        ),
        OpKind::GlobalGet(global) => format!("%{index} = global.get {global} : {ty}"),
        OpKind::GlobalSet { global, value } => {
            format!("global.set {global} = %{}", value.0)
        }
        OpKind::ObjectNew { frame } => {
            let where_ = if *frame { "frame" } else { "heap" };
            format!("%{index} = object.new {where_} : {ty}")
        }
        OpKind::Retain(object) | OpKind::Release(object) => render_refcount(&op.kind, *object),
        OpKind::FieldGet { object, field } => {
            format!("%{index} = field.get %{}.{field} : {ty}", object.0)
        }
        OpKind::OpenFieldGet { object, arms } => format!(
            "%{index} = field.get.open %{} over {} : {ty}",
            object.0,
            render_arms(arms)
        ),
        OpKind::OpenFieldSet {
            object,
            arms,
            value,
        } => format!(
            "field.set.open %{} over {} = %{}",
            object.0,
            render_arms(arms),
            value.0
        ),
        OpKind::SharedFieldGet { value, arms, field } => {
            render_shared_field(index, *value, arms, *field, &ty)
        }
        OpKind::FieldSet {
            object,
            field,
            value,
        } => format!("field.set %{}.{field} = %{}", object.0, value.0),
        OpKind::CellReady { cell, name } => {
            format!("cell.ready %{} `{name}`", cell.0)
        }
        OpKind::ArrayGet { .. } | OpKind::ArraySet { .. } => render_element(index, &ty, &op.kind),
        OpKind::Await { .. } | OpKind::Yield { .. } | OpKind::Suspend { .. } => {
            suspension(index, op)
        }
        OpKind::Unary { op: un, operand } => {
            format!("%{index} = {} %{} : {ty}", render_un(*un), operand.0)
        }
        OpKind::Call {
            callee,
            args,
            frame,
        } => render_call(index, &ty, callee, args, *frame),
        OpKind::Return(v) => v.map_or_else(|| "ret".to_owned(), |v| format!("ret %{}", v.0)),
    }
}

fn render_terminator(terminator: &nts_core::hir::Terminator) -> String {
    use nts_core::hir::Terminator;
    let args = |values: &[nts_core::hir::ValueId]| {
        if values.is_empty() {
            String::new()
        } else {
            format!(
                "({})",
                values
                    .iter()
                    .map(|v| format!("%{}", v.0))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
    };
    match terminator {
        Terminator::Return(Some(v)) => format!("ret %{}", v.0),
        Terminator::Return(None) => "ret".to_owned(),
        Terminator::Jump { target, args: a } => format!("jump b{}{}", target.0, args(a)),
        Terminator::Branch {
            cond,
            then_target,
            then_args,
            else_target,
            else_args,
        } => format!(
            "br %{}, b{}{}, b{}{}",
            cond.0,
            then_target.0,
            args(then_args),
            else_target.0,
            args(else_args),
        ),
        Terminator::Unreachable => "unreachable".to_owned(),
        // Printed apart from `unreachable`, because the difference is the
        // whole point of the two: this one is an absence the verifier has
        // to prove dead, and reading a dump is where you would first
        // notice one where it does not belong.
        Terminator::FellThrough => "fell through".to_owned(),
    }
}

/// The word a unary operation prints as, which `expect-ir` names it by.
const fn render_un(op: nts_core::hir::UnOp) -> &'static str {
    match op {
        nts_core::hir::UnOp::Neg => "neg",
        nts_core::hir::UnOp::Not => "not",
        nts_core::hir::UnOp::ToInt32 => "toint32",
        nts_core::hir::UnOp::ToUint32 => "touint32",
        nts_core::hir::UnOp::Floor => "floor",
        nts_core::hir::UnOp::Ceil => "ceil",
        nts_core::hir::UnOp::Trunc => "trunc",
        nts_core::hir::UnOp::Sqrt => "sqrt",
        nts_core::hir::UnOp::Round => "round",
        nts_core::hir::UnOp::Abs => "abs",
        nts_core::hir::UnOp::Truthy => "truthy",
    }
}

const fn render_bin(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "add",
        BinOp::Sub => "sub",
        BinOp::Mul => "mul",
        BinOp::Div => "div",
        BinOp::Rem => "rem",
        BinOp::Concat => "concat",
        BinOp::Lt => "lt",
        BinOp::Le => "le",
        BinOp::Gt => "gt",
        BinOp::Ge => "ge",
        BinOp::Eq => "eq",
        BinOp::Ne => "ne",
        BinOp::BitAnd => "and",
        BinOp::BitOr => "or",
        BinOp::BitXor => "xor",
        BinOp::Shl => "shl",
        BinOp::Shr => "shr",
        BinOp::UShr => "ushr",
        BinOp::Min => "min",
        BinOp::Max => "max",
    }
}

/// Every type the frontend resolved, as the schema records it.
fn print_types(tsconfig: &Utf8Path) -> Result<()> {
    let mut source = frontend_for(tsconfig)?;
    let snapshot = capture_project(&mut source, tsconfig)?;
    for (index, record) in snapshot.types.iter().enumerate() {
        let named = record
            .symbol
            .and_then(|symbol| snapshot.symbols.get(symbol.0 as usize))
            .map_or_else(String::new, |symbol| format!(" `{}`", symbol.name));
        let arguments = snapshot
            .type_arguments
            .get(&nts_semantic_schema::TypeId(
                u32::try_from(index).unwrap_or(0),
            ))
            .map_or_else(String::new, |args| format!(" args{args:?}"));
        println!("#{index}{named}{arguments} {:?}", record.kind);
    }
    // What each type extends. A generic class that extends another is the one
    // place the checker's answer is not obvious from the type list alone.
    for (ty, bases) in &snapshot.base_types {
        println!(
            "base #{} -> {:?}",
            ty.0,
            bases.iter().map(|b| b.0).collect::<Vec<_>>()
        );
    }
    // Signatures too. A type prints as `Function(SignatureId(2))`, which says
    // nothing about what the call takes -- and for a generic call, whether the
    // checker handed back the *instantiated* signature is the question the
    // monomorphizer turns on.
    for (index, signature) in snapshot.signatures.iter().enumerate() {
        let parameters: Vec<String> = signature
            .parameters
            .iter()
            .map(|parameter| format!("{}: #{}", parameter.name, parameter.ty.0))
            .collect();
        let generic = if signature.type_parameters.is_empty() {
            String::new()
        } else {
            format!(" <{:?}>", signature.type_parameters)
        };
        println!(
            "sig#{index}{generic} ({}) -> #{}",
            parameters.join(", "),
            signature.return_type.0
        );
    }
    // And each type a binding implements (`@ntsBoundBy`), in id order: which
    // lib.dom type is which `nts:dom` handle is a question this command should
    // answer without a lowering to read it back from.
    let mut bound: Vec<_> = snapshot.bound_types.iter().collect();
    bound.sort();
    for (used, by) in bound {
        println!("bound #{} -> #{}", used.0, by.0);
    }
    Ok(())
}

/// What an emission wrote that a standalone build links, as
/// [`write_standalone`] needs it.
#[derive(Clone, Copy)]
struct Linked<'a> {
    /// `program.c`, or `program.ll` when the LLVM backend rendered the
    /// program: the one file the printed link line differs in.
    program_file: &'a str,
    /// The runtime's other sources the build compiles beside it.
    sources: &'a [&'a str],
    /// Whether the program has a witness to link.
    witness: bool,
    /// What the backend declined, by name.
    declined: &'a [String],
}

/// The entry point of a standalone program, and the host it needs.
///
/// Both are a *choice* rather than part of the runtime: an embedder with its
/// own loop supplies its own host and links none of this, and a library product
/// has no loop at all.
fn write_standalone(
    program: &hir::Program,
    out: &Utf8Path,
    linked: &Linked<'_>,
    linking: bool,
    host: nts_codegen_c::LoopHost,
    report: &mut EmissionReport,
) -> Result<()> {
    let Linked {
        program_file: program_unit,
        sources,
        witness,
        declined,
    } = *linked;
    // A program that is only declarations has nothing to evaluate, and calling
    // a function that was never emitted is a link error.
    //
    // **The HIR having it is not the same as the backend emitting it.** This
    // asked `program.funcs` alone, and an emitter *decline* -- `NTS2008`, a
    // value the C backend cannot erase yet -- removes the body afterwards. So
    // `main.c` declared `module__init`, called it, and nothing defined it:
    //
    //     const m = new Map<string, bigint>();   // NTS2008 on the erase
    //     main.c:(.text+0x12): undefined reference to `module__init'
    //
    // `emit-c` printed the decline on stderr and **exited 0**, having written a
    // program that cannot link. `Emitted::refused` exists for exactly this
    // question -- "did the body get emitted" -- and its doc records the same
    // failure for the Node-API wrapper, which was taught to consult it. The
    // executable path was not, so the story happened a second time one output
    // over.
    let initializes = program
        .funcs
        .iter()
        .any(|func| func.name == hir::lower::MODULE_INIT)
        && !declined.iter().any(|name| name == hir::lower::MODULE_INIT);
    std::fs::write(
        out.join(nts_codegen_c::UV_HOST_HEADER_NAME),
        nts_codegen_c::UV_HOST_HEADER,
    )?;
    std::fs::write(
        out.join(nts_codegen_c::UV_HOST_SOURCE_NAME),
        nts_codegen_c::UV_HOST_SOURCE,
    )?;
    for (name, text) in host.files().into_iter().flatten() {
        std::fs::write(out.join(name), text)?;
    }
    let main_path = out.join("main.c");
    let main = nts_codegen_c::main_for(nts_codegen_c::MainShape {
        initializes,
        host,
        autorelease_pool: program.objc,
    });
    std::fs::write(&main_path, main).with_context(|| format!("writing {main_path}"))?;
    // Named here for the reason the library path names it: it is the only
    // output whose value depends on a consumer choosing to include it, and an
    // artifact nobody is told about reads, later, as one that was never
    // generated. This path wrote it and did not say so.
    //
    // It is written whenever a *reachable* native binding exists, which is not
    // the same as the program having one: with `--main` a module's exports are
    // not roots, so a library-shaped program built as an executable prunes every
    // binding and needs no witness. That difference looked like `--main`
    // suppressing it until a program that calls one at top level said otherwise.
    report.out(format_args!(
        "wrote {program_unit}, main.c, {}, {}, {}{}{} to {out}",
        sources.join(", "),
        nts_codegen_c::UV_HOST_HEADER_NAME,
        nts_codegen_c::UV_HOST_SOURCE_NAME,
        host.files()
            .map_or_else(String::new, |[(header, _), (source, _)]| format!(
                ", {header}, {source}"
            )),
        if witness {
            format!(", {}", nts_codegen_c::NATIVE_WITNESS_NAME)
        } else {
            String::new()
        },
    ));
    // Every translation unit the program needs, which is not a fixed list: a
    // program that converts case gets `nts_unicode.c` too, and printing a
    // command that omits it is printing a link error.
    //
    // `--gc-sections` is not a micro-optimisation here. The Unicode tables are
    // one library's worth of data of which a program uses the part it calls,
    // and the linker is what knows which part: measured on a program that
    // converts case, the tables cost 81 KB linked whole and 10 KB after
    // stripping. The same flags take a `hello` with no Unicode at all from
    // 81 KB to 16 KB, because most of the runtime is unreachable from any one
    // program too.
    if !linking {
        let glib_source = host
            .source()
            .map_or_else(String::new, |source| format!(" {source}"));
        let glib_flags = match host {
            nts_codegen_c::LoopHost::Libuv => "",
            nts_codegen_c::LoopHost::Glib => " $(pkg-config --cflags --libs glib-2.0)",
            nts_codegen_c::LoopHost::CoreFoundation => " -lobjc -framework CoreFoundation",
            // user32 for the message window; libuv's own system libraries
            // come from the selected Node recipe when a Windows build needs libuv
            // whichever host runs it.
            nts_codegen_c::LoopHost::Win32 => " -luser32",
        };
        // **This line is an interface**: `tooling/census/attempt262.ts` reads
        // it back and runs it, `cc` and all, split into one compile per source.
        // So it stays `cc` -- any C compiler -- and carries `compile_flags`'
        // `OPTIMIZE`, which every C compiler takes, and not LTO, which only
        // clang's linker reads. Spelled `clang` once, it lost the harness its
        // `-std=c11`, and 38 test262 cases met glibc's `y1` in a program
        // compiled as GNU C.
        let optimize = nts_codegen_common::compile_flags::OPTIMIZE.join(" ");
        report.out(format_args!(
            "  cc -std=c11 {optimize} -ffunction-sections -fdata-sections -Wl,--gc-sections \\\n     -I. main.c {program_unit} {} {}{glib_source} -luv -lm{glib_flags} -o program",
            sources.join(" "),
            nts_codegen_c::UV_HOST_SOURCE_NAME
        ));
    }
    Ok(())
}

/// Lower a project and print the C it becomes.
/// `nts emit-llvm <tsconfig>` — the same program, rendered as LLVM IR.
///
/// Prints rather than writes: the slice it renders is scalar, so there is no
/// runtime to place beside it yet and a file would suggest otherwise.
/// What this build is producing.
///
/// **One value, computed once, because it was four reads of
/// `std::env::args()`.** `--main` was asked in `selected_roots`, again in
/// `configured_surface`, and again in `emit_c` -- where it decided both which
/// functions survive and whether to write a `main()`. `--napi` was a fourth. A
/// question asked in four places is four places to answer it differently, which
/// is how `emit-c` came to accept `--entry` and ignore it.
///
/// It also gives a configured product somewhere to say the same thing. A
/// `node-addon` product *is* `--napi` and an `application` *is* `--main`, so
/// `nts build` does not synthesize flags to pass to itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Shape {
    /// A program with an entry point: module evaluation, then the loop.
    Executable,
    /// A Node addon: a library to its host, published through Node-API.
    Addon,
    /// A library, or a bare emit that claims to be neither.
    Library,
}

impl Shape {
    /// The product installs a surviving landing only for Node-API entries.
    /// Open library roots and backend identity do not answer this question.
    fn entry_unwind(self) -> hir::EntryUnwind {
        match self {
            Self::Executable | Self::Library => hir::EntryUnwind::Terminal,
            Self::Addon => hir::EntryUnwind::Resuming,
        }
    }

    /// From the command line, which is what a bare `emit-*` has to go on.
    fn from_flags() -> Self {
        let args: Vec<String> = std::env::args().collect();
        if args.iter().any(|arg| arg == "--main") {
            Self::Executable
        } else if args.iter().any(|arg| arg == "--napi") {
            Self::Addon
        } else {
            Self::Library
        }
    }

    /// From a configured product's kind, which is the same claim written down.
    fn of(kind: &str) -> Self {
        match kind {
            "application" | "executable" => Self::Executable,
            "node-addon" => Self::Addon,
            _ => Self::Library,
        }
    }
}

/// `nts build [<project>] [--product <name>]` — every artifact the config declares.
///
/// **The command that was missing.** `nts` had seventeen subcommands and none of
/// them built anything: `emit-c` wrote C, and then twenty-two hand-written
/// `build.sh` in this tree each reconstructed the rest of the pipeline. A person
/// had to know which emitter their target wanted, that `--napi` goes with a Node
/// addon and `--main` with a program, and which compiler flags come next. Every
/// one of those is written down in `nts.config.ts` already.
///
/// So this asks the config and nothing else. The backend comes from the target,
/// the shape from the product's kind, the surface from its entry. There are no
/// flags to get right because there is nothing left for a flag to say.
///
/// **Refuses by name.** A target whose backend cannot yet write a program is
/// named, with the backend, rather than skipped -- a build that silently omits
/// one of three targets is worse than one that stops, because the missing
/// artifact is discovered by whoever links against it.
#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn build(rest: &[String]) -> Result<()> {
    let allow_partial = rest.iter().any(|arg| arg == "--partial");
    let tsconfig = project(rest)?;
    let Some(config_path) = nts_build::config::beside(&tsconfig) else {
        bail!(
            "no `{}` beside {tsconfig}. `nts build` builds what a config declares; \
             without one there is nothing that says what the artifacts are",
            nts_build::config::FILE_NAME
        )
    };
    let resolved = nts_build::config::resolve(&config_path)?;
    let chosen = chosen_products(&resolved)?;
    if chosen.is_empty() {
        // **A package is not nothing to build.** It contributes sources to its
        // consumers, and if any of them import a `c:` module it cannot
        // typecheck on its own until the binding exists -- which made every
        // package with native code uncheckable in isolation, in an editor or in
        // `tsc -b`. Generating them is the build this project has.
        //
        // Into the package, because here the package *is* the project. That is
        // the same rule as everywhere else rather than an exception to it.
        let ids: Vec<String> = resolved.targets.clone().unwrap_or_default();
        if resolved.native.iter().any(|entry| entry.header.is_some()) && !ids.is_empty() {
            generate_bindings(&tsconfig, &ids, &mut std::io::stdout())?;
            println!("{config_path} declares no products; bound what its sources import");
            return Ok(());
        }
        bail!(
            "{config_path} declares no products. A package that only contributes \
             sources to its consumers has nothing of its own to build"
        )
    }

    let root = output_root(rest, &tsconfig);
    refuse_unwritable_integrations(&resolved)?;
    let only_os = rest
        .windows(2)
        .find(|pair| pair[0] == "--os")
        .map(|pair| pair[1].clone());
    let cache_dir = cache_directory(&tsconfig, &resolved);
    let mut built = 0usize;
    let mut refused = 0usize;
    for (name, product) in chosen {
        if product.targets.is_empty() {
            bail!("product `{name}` names no targets, so there is nothing to build it for")
        }
        let emission = Emission {
            shape: Shape::of(&product.kind),
            product: Some((name, product)),
            linking: true,
            allow_partial,
            // Each native target resolves its own (`build_c`).
            host: None,
            abi: native_abi(host_os(), host_arch()),
            llvm: None,
            counting: nts_codegen_common::release::Counting::Off,
            census: false,
        };
        for target in targets_for(name, product, only_os.as_deref())? {
            // **Before anything is written.** A kind whose packaging does not
            // exist would otherwise emit, compile, and produce a file of the
            // wrong format under the right name -- an `aar` product built a
            // `.jar`, which Gradle cannot resolve and which a reader has no
            // reason to doubt. Refusing after the output directory exists is
            // also worse than refusing before it.
            refuse_unpackaged(name, &product.kind, target)?;
            refuse_unidentified_bundle(name, product, target)?;
            // **Before the emitter, not before the packager.** The SDK is the
            // one input to an APK that a machine can simply not have, and
            // discovering that after a full compile and a packaged jar spends
            // the whole build to deliver a message that was available in a
            // `stat`. It is also what makes the refusal testable: with no SDK
            // the run has to fail *here*, and it used to fail one step later
            // inside `jar`, reporting nothing.
            //
            // **Keyed on the OS and not on the backend**, which is the bug the
            // first version shipped: `target.jvm({ release: 17 })` is an
            // ordinary desktop program on the same backend, and it was sent
            // down this path and told to run `sdkmanager "platforms;java-17"`.
            // An APK is a property of Android, not of the JVM.
            let android = (target.os == "android"
                && matches!(product.kind.as_str(), "application" | "executable"))
            .then(|| android_sdk(name, target))
            .transpose()?;
            // Resolve before bindings: an unsupported IR driver must not start
            // a binding, compilation or link step. Carry this same toolchain
            // through the build, including its cached compiler identification.
            let tools = matches!(target.backend.as_str(), "c" | "llvm")
                .then(|| toolchain_for(name, target))
                .transpose()?;
            // **Declarations before bodies.** A `c:` module the program imports
            // has no `.d.ts` until one is generated from the header a config
            // names, and the program does not typecheck without it -- so this
            // runs before the emitter sees anything.
            //
            // Skipped entirely unless some config in the project declares a
            // header, which is every project with no native code: the check is a
            // `stat` and the snapshot it would otherwise cost is not taken.
            // A cheap guard on an expensive step: generating bindings needs a
            // snapshot, and taking one to find there is no native code anywhere
            // would put a frontend run on every build in the tree. Read from the
            // config this command already resolved rather than resolving it
            // again, which would be a second `node` for the same answer.
            //
            // **A workspace member counts too, and not because of its own
            // config.** An app declaring no native code can still import a
            // package that does -- `apps/native` has no `native:` and its
            // program contains `crypto-core`'s `c:digest`.
            // **Any native root, not only one with a header.** A header is what
            // a *binding* needs; a `.c` beside it is compiled either way, and
            // its directory is on the include path the witness uses. Gating on
            // the header meant `native-copy` -- which declares `sources({ dir })`
            // and no header -- had neither, and its witness failed to find
            // `point.h` for a reason that is not what a witness checks.
            //
            // **Unconditional, and it took three narrowings to get here.** This
            // was gated on the project declaring native code, then on that or
            // being in a workspace, then on either or targeting the JVM -- each
            // widening prompted by finding something the narrower rule had been
            // silently dropping: a package's Java, its manifest fragment, and
            // finally its `targets` claim.
            //
            // The claim is what settles it. A package declaring what it
            // supports exists so a consumer outside that set fails *here*
            // rather than at link time with a missing symbol, and a heuristic
            // deciding whether to look means the refusal does not fire for a
            // whole class of project. A correctness refusal that runs only
            // sometimes is worth less than what the gate costs.
            //
            let config_roots = generate_bindings(
                &tsconfig,
                std::slice::from_ref(&target.id),
                &mut std::io::stdout(),
            )?;
            let mut native = native_sources(&config_roots, target)?;
            // **At configuration time, naming the package**, which is the whole
            // point of a package declaring what it supports: the alternative is
            // a link error about a symbol, in a file the reader did not write,
            // for a platform the package never claimed.
            refuse_unclaimed_target(name, &config_roots, target, &tsconfig)?;
            // **Before the output directory is announced**, because an
            // unsatisfiable claim is a configuration error and printing
            // `building ...` first says a build started that never could.
            let needs = dependencies_for(&config_roots, target)?;
            // What a resolver checked out as source -- a pod -- compiles
            // beside the package's own.
            native.extend(module_sources(&needs.native, target)?);
            let out = root.join(name).join(target_directory(target));
            println!("building `{name}` for {} into {out}", target.id);
            // A claim that contributes nothing to link against still says so,
            // because a resolver nobody read looks exactly like one that
            // resolved to nothing.
            for note in &needs.notes {
                println!("  {note}");
            }
            let omissions = match target.backend.as_str() {
                backend @ ("c" | "llvm") => {
                    let emission = Emission {
                        llvm: (backend == "llvm").then(|| {
                            llvm_platform(&target.os, target.arch.as_deref().unwrap_or(host_arch()))
                        }),
                        ..emission
                    };
                    build_c(
                        name,
                        product,
                        &out,
                        target,
                        &tsconfig,
                        emission,
                        &native,
                        cache_dir.as_deref(),
                        &needs,
                        tools.context("native build toolchain")?,
                    )?
                }
                "jvm" => build_jvm(
                    name,
                    product,
                    &out,
                    target,
                    &tsconfig,
                    emission,
                    &config_roots,
                    android.as_ref(),
                    &needs,
                )?,
                other => bail!(
                    "product `{name}` names backend `{other}`, which is not one of c, llvm, jvm"
                ),
            };
            omissions.write(&out, name, &target.backend, &target_directory(target))?;
            refused += omissions.len();
            if allow_partial {
                println!(
                    "  partial build requested: {} refusal record(s); see {}",
                    omissions.len(),
                    out.join("build-manifest.json")
                );
            }
            built += 1;
        }
    }
    // **After the artifacts, because a hook names them.** The `CMake` package
    // points at paths this loop just produced, and emitting it first would
    // write a file describing an artifact that might never have appeared.
    emit_integrations(&resolved, &tsconfig, &root)?;
    if refused > 0 {
        println!("{built} artifact(s) under {root}, PARTIAL: {refused} refusal record(s)");
    } else {
        println!("{built} artifact(s) under {root}");
    }
    Ok(())
}

/// A `c:` module a program imports and nothing declares, and the file wanting it.
///
/// **From the checker's own diagnostics**, which is the only thing that knows
/// what failed to resolve. A scan of the sources for `from "c:..."` would answer
/// a different question -- what the text contains -- and would find specifiers
/// in comments and strings, and miss nothing being wrong with them.
///
/// `TS2307` is the code and the module is the quoted half of its message. Both
/// are the checker's, not ours, which is the cost: a message reworded upstream
/// is a binding silently not generated. The floor against that is the build
/// failing on the same unresolved import afterwards, which is what happened
/// before any of this existed.
fn unresolved_foreign(
    snapshot: &nts_semantic_schema::SemanticSnapshot,
) -> Vec<(String, Utf8PathBuf)> {
    let mut wanted = Vec::new();
    for diagnostic in &snapshot.diagnostics {
        // A module not bound yet, or -- for the Windows Runtime -- one bound
        // only in part, because another namespace named some of its types,
        // that lacks a name the program imports from it. `import {
        // MemoryBuffer } from "winrt:Windows.Foundation"` beside a
        // `Windows.Foundation` bound for its `IClosable` resolved the module,
        // answered TS2305, and was never bound whole.
        let module = match diagnostic.code.as_str() {
            "TS2307" => diagnostic.message.split('\'').nth(1),
            "TS2305" => diagnostic
                .message
                .split('"')
                .nth(1)
                .filter(|module| module.starts_with("winrt:")),
            _ => None,
        };
        let Some(module) = module else { continue };
        if !module.starts_with("c:")
            && !module.starts_with("winrt:")
            && module != nts_core::hir::native::SCALARS_MODULE
        {
            continue;
        }
        let Some(source) = snapshot.sources.get(diagnostic.primary.file.0 as usize) else {
            continue;
        };
        let at = Utf8PathBuf::from(source.display_path.as_str());
        if !wanted
            .iter()
            .any(|(m, f): &(String, Utf8PathBuf)| m == module && f == &at)
        {
            wanted.push((module.to_owned(), at));
        }
    }
    wanted
}

/// The names a file imports from one module.
///
/// **The import list is the binding's surface.** `nts bind-c` binds nothing
/// unless told what -- `--module` alone produces `declare module "c:digest" {}`
/// -- and the program has already said: `import { digest32 } from "c:digest"`
/// names the module and the function in one statement, which is where a reader
/// looks anyway. A config field repeating it would be the duplicate this lane
/// keeps deleting.
///
/// Type-only imports are separated because they are records rather than
/// functions, and `nts bind-c` takes them as `--record`.
fn imported_names(file: &Utf8Path, module: &str) -> Result<(Vec<String>, Vec<String>)> {
    let text = std::fs::read_to_string(file).with_context(|| format!("reading {file}"))?;
    let mut values = Vec::new();
    let mut types = Vec::new();
    for statement in text.split("import ").skip(1) {
        let Some((clause, rest)) = statement.split_once(" from ") else {
            continue;
        };
        let Some(spelled) = rest.split(['"', '\'']).nth(1) else {
            continue;
        };
        if spelled != module {
            continue;
        }
        let type_only = clause.trim_start().starts_with("type ");
        let Some(braced) = clause.split_once('{').and_then(|(_, r)| r.split_once('}')) else {
            continue;
        };
        for name in braced.0.split(',') {
            let name = name.trim();
            let (kind, name) = match name.strip_prefix("type ") {
                Some(rest) => (true, rest.trim()),
                None => (type_only, name),
            };
            // `a as b` renames on import; the binding is asked for `a`.
            let name = name.split_whitespace().next().unwrap_or(name);
            if name.is_empty() {
                continue;
            }
            if kind { &mut types } else { &mut values }.push(name.to_owned());
        }
    }
    if values.is_empty() && types.is_empty() {
        bail!(
            "`{file}` imports from `{module}` and this could not read which names. \
             The import list is what a binding is generated from"
        )
    }
    Ok((values, types))
}

/// Generate the bindings a program's `c:` imports need, before it is compiled.
///
/// This is the first phase of the order `docs/records/notebooks/nts-config.md` describes and the
/// config's own comments argue for: **declarations before bodies.** Bind the
/// native declarations, then typecheck and emit against them, then compile the
/// native sources. Mutual recursion resolves the same way and for the same
/// reason.
///
/// Returns how many were written. Nothing to do is the overwhelmingly common
/// case and costs one snapshot, taken only when a config nearby declares a
/// header at all.
/// `targets` is a set rather than one, because a package is built for all of
/// them at once: `notifications` declares five, and the header for
/// `c:notifications` exists under exactly one. Refusing per target reported "0
/// native roots with a header for android-29" for a module only `linux.ts`
/// imports, which is a true sentence about the wrong question.
/// Each binding it writes is announced on `progress`: a build's own output,
/// and a listing's diagnostic stream, whose stdout is the listing.
fn generate_bindings(
    tsconfig: &Utf8Path,
    targets: &[String],
    progress: &mut dyn std::io::Write,
) -> Result<Vec<Utf8PathBuf>> {
    let mut source = frontend_for(tsconfig)?;
    // Errors are the point of this snapshot, so they are not reported here.
    let snapshot = capture_project(&mut source, tsconfig)?;
    let project = tsconfig.parent().unwrap_or_else(|| Utf8Path::new("."));
    let wanted = unresolved_foreign(&snapshot);
    // Every package the program's files belong to, whether or not it needed a
    // binding: a package can contribute native code that only the C side calls
    // -- a callback implementation -- and that still has to be compiled in.
    let mut roots: Vec<Utf8PathBuf> = Vec::new();
    for source in &snapshot.sources {
        let file = Utf8PathBuf::from(source.display_path.as_str());
        if let Some(config) = nts_build::config::above(&file)
            && !roots.contains(&config)
        {
            roots.push(config);
        }
    }
    // A `c:Name-Version` module this machine has GIR for is GTK's platform,
    // installed from the store when the program is opened
    // (`gir_surface::GirBindings`), and no binding of this phase's.
    let search = bind_gir::search_path();
    // What an older `nts` generated here -- `types/gir`, marked by its stamp
    // -- declares the same `c:` modules and would shadow the store's, with
    // nothing to say they are stale: the checker finds them, and the store is
    // never asked. The stamp says `nts` wrote the directory, so `nts` takes
    // it away, once.
    let generated_here = project.join("types").join("gir");
    if generated_here.join(".nts-stamp").is_file() {
        std::fs::remove_dir_all(&generated_here)
            .with_context(|| format!("removing {generated_here}"))?;
        eprintln!(
            "note: removed {generated_here}, the GIR bindings an older nts generated there; they come from the platform store now"
        );
    }
    // A `winrt:` or `c:Windows.Win32.*` module is Windows' platform,
    // installed from the store when the program is opened
    // (`windows_surface::WindowsBindings`). What an older `nts` generated
    // into `types/winrt` or `types/winmd` would shadow it, as `types/gir`
    // would GTK's, so it goes the same way.
    for (generated, what) in [("winrt", "Windows Runtime"), ("winmd", "Win32")] {
        let generated_here = project.join("types").join(generated);
        if generated_here.join(".nts-stamp").is_file() {
            std::fs::remove_dir_all(&generated_here)
                .with_context(|| format!("removing {generated_here}"))?;
            eprintln!(
                "note: removed {generated_here}, the {what} bindings an older nts generated there; they come from the platform store now"
            );
        }
    }
    for (module, file) in wanted {
        if bind_gir::namespace_of(&module, &search).is_some() {
            continue;
        }
        if bind_winmd::namespace_of(&module).is_some()
            || bind_winmd::winrt::namespace_of(&module).is_some()
        {
            continue;
        }
        bind_one(&module, &file, targets, project, progress)?;
    }
    Ok(roots)
}

/// Generate one binding: the module a file imports, from the header its package
/// names.
fn bind_one(
    module: &str,
    file: &Utf8Path,
    targets: &[String],
    into: &Utf8Path,
    progress: &mut dyn std::io::Write,
) -> Result<()> {
    {
        // **`c:types` and `@nts/scalars` are the compiler's, and no header
        // declares them.** They hold the memory vocabulary (`Ptr`, `Struct`)
        // and the scalar kinds (`c_int`, `Uint32`, `Float64`) that say how a
        // TypeScript value crosses to C, and every generated binding imports
        // from them. Binding one from a package's header is the wrong question,
        // and asking it produced `no complete definition of \`Uint32\` in these
        // headers`: a true sentence naming something the reader cannot act on,
        // about a module their package was never supposed to declare.
        //
        // The fix is a path, so the message is the path: `libc.d.ts` declares
        // `c:types` and references the scalar library. Nothing distributes it
        // yet -- every tsconfig in the tree that uses a `c:` module lists it by
        // hand -- which is a gap in its own right, and naming it here is the
        // least this can do until it closes.
        if [
            nts_core::hir::native::TYPES_MODULE,
            nts_core::hir::native::SCALARS_MODULE,
        ]
        .contains(&module)
        {
            bail!(
                "`{file}` imports `{module}`, which is the compiler's own module \
                 rather than one a package declares -- so no header can define it. \
                 Add `runtime/native/libc.d.ts` to this project's tsconfig, in \
                 `files` or `include`, the way every other `c:` consumer in the tree \
                 does"
            )
        }
        let Some(config_path) = nts_build::config::above(file) else {
            bail!(
                "`{file}` imports `{module}` and there is no `{}` above it to say which \
                 header declares it",
                nts_build::config::FILE_NAME
            )
        };
        let package = config_path.parent().unwrap_or_else(|| Utf8Path::new("."));
        let resolved = nts_build::config::resolve(&config_path)?;
        let headers: Vec<&nts_build::config::NativeSources> = resolved
            .native
            .iter()
            .filter(|entry| {
                // **No floor, because there is no consumer here.** These are
                // the package's own declared ids, bound so it typechecks in
                // isolation; the id is both the surface and the floor.
                entry.header.is_some() && targets.iter().any(|id| entry.covers(id, None))
            })
            .collect();
        let [entry] = headers.as_slice() else {
            bail!(
                "`{module}` is imported by `{file}` and {config_path} declares {} native \
                 root(s) with a header for {}. One is a binding; several is a question \
                 only the config can answer",
                headers.len(),
                targets.join(", ")
            )
        };
        // **As the program's C includes it, not where this machine keeps it.**
        // Every compile that reads a package's header -- the program, its
        // native witness, the package's own C -- has the package's native
        // directory on its include path (`program_includes`, `check_witness`),
        // so the binding names the header relative to that directory, quoted,
        // as every hand-written package binding does (`@ntsHeader "report.h"`).
        // It named the absolute path once, and the binding is checked in: the
        // workspace fixture then compiled against the shared checkout's header
        // from every other tree, and stopped compiling at all when the corpora
        // moved under `tests/`.
        let sources = package.join(&entry.dir);
        let header = header_as_included(
            &sources,
            &package.join(entry.header.as_deref().unwrap_or_default()),
        )?;
        let (values, types) = imported_names(file, module)?;
        // **Into the project being built, not into the package.** The binding
        // is an artifact of *this* build: writing it under a dependency would
        // mutate somebody else's source tree, and the app's program does not
        // reach there anyway -- it resolves the package through `paths` and its
        // own `include` is what governs. Two apps depending on one package each
        // get their own, which is what self-contained means.
        let out = into
            .join("types")
            .join(format!("{}.d.ts", module.replace([':', '/'], "-")));
        std::fs::create_dir_all(out.parent().unwrap_or(into))
            .with_context(|| format!("creating {out}"))?;
        let mut command = std::process::Command::new(std::env::current_exe()?);
        command.arg("bind-c").arg("--module").arg(module);
        command.arg("--header").arg(&header);
        command.arg("--clang").arg(format!("-I{sources}"));
        for name in &values {
            command.arg("--fn").arg(name);
        }
        for name in &types {
            command.arg("--record").arg(name);
        }
        // **The package's own dependency claims reach the header too.** A
        // header that includes `<gtk/gtk.h>` is only readable with gtk4's
        // `--cflags`, which the program's compile gets from the same claim --
        // so without them this read a header the build could compile and
        // reported that clang could not.
        for id in targets {
            let claimed =
                nts_build::dependencies::resolve(package, &resolved.dependencies, id, None)
                    .with_context(|| {
                        format!("resolving the dependencies `{config_path}` declares")
                    })?;
            for flag in claimed.cflags {
                command.arg("--clang").arg(flag);
            }
        }
        command.arg("--out").arg(out.as_str());
        let output = command.output().context("running `nts bind-c`")?;
        if !output.status.success() {
            bail!(
                "generating the binding for `{module}` failed:\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        writeln!(
            progress,
            "  bound {module} from {} into {out}",
            entry.header.as_deref().unwrap_or_default()
        )
        .context("announcing a generated binding")?;
    }
    Ok(())
}

/// A package's header as a program's C includes it: quoted, and relative to the
/// package's native directory, which every compile of such a program has on its
/// include path. A header outside that directory is reached with `..` from it.
fn header_as_included(sources: &Utf8Path, header: &Utf8Path) -> Result<String> {
    let parts = |path: &Utf8Path| -> Result<Vec<String>> {
        let path = std::path::absolute(path).with_context(|| format!("resolving {path}"))?;
        let mut parts: Vec<String> = Vec::new();
        for component in path.components() {
            match component {
                std::path::Component::ParentDir => {
                    parts.pop();
                }
                std::path::Component::Normal(name) => {
                    parts.push(name.to_string_lossy().into_owned());
                }
                _ => {}
            }
        }
        Ok(parts)
    };
    let from = parts(sources)?;
    let to = parts(header)?;
    let shared = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut spelled: Vec<&str> = vec![".."; from.len() - shared];
    spelled.extend(to[shared..].iter().map(String::as_str));
    Ok(format!("\"{}\"", spelled.join("/")))
}

/// Every native source a program's packages contribute, for one target.
///
/// `sources({ dir })` is a directory of C that belongs to a package, and the
/// package's own config is what says so. A `.c` in it is a translation unit like
/// any other -- the difference is only that a person wrote it.
fn native_sources(
    roots: &[Utf8PathBuf],
    target: &nts_build::config::Target,
) -> Result<Vec<NativeSource>> {
    let mut found = Vec::new();
    for config_path in roots {
        let package = config_path.parent().unwrap_or_else(|| Utf8Path::new("."));
        let Ok(resolved) = nts_build::config::resolve(config_path) else {
            continue;
        };
        for entry in &resolved.native {
            if !entry.covers(&target.id, target.minimum_version.as_deref()) {
                continue;
            }
            found.extend(directory_sources(
                &package.join(&entry.dir),
                target,
                &entry.dir,
            )?);
        }
    }
    // What the target links besides: the native half of its `surface`, read
    // as a package's own directory is. Missing is an error here, where a
    // package's is not: no package can stand in for the target's.
    for directory in &target.native {
        if !directory.is_dir() {
            bail!(
                "target `{}` links the native directory {directory}, which is not there",
                target.id
            );
        }
        found.extend(directory_sources(directory, target, directory.as_str())?);
    }
    found.sort();
    Ok(found)
}

/// The translation units of one native directory, as `compiled_here` picks
/// them: none where the directory cannot be read.
fn directory_sources(
    directory: &Utf8Path,
    target: &nts_build::config::Target,
    owner: &str,
) -> Result<Vec<NativeSource>> {
    let module = directory.file_name().unwrap_or("native").to_owned();
    let Ok(listing) = std::fs::read_dir(directory) else {
        return Ok(Vec::new());
    };
    let mut found = Vec::new();
    for item in listing.flatten() {
        let path = Utf8PathBuf::from_path_buf(item.path())
            .map_err(|bad| anyhow!("{} is not UTF-8", bad.display()))?;
        if compiled_here(&path, target, owner)? {
            let object = Utf8PathBuf::from(format!("{}.o", path.file_name().unwrap_or("native")));
            found.push(NativeSource {
                directory: directory.to_owned(),
                path,
                module: module.clone(),
                include: Vec::new(),
                headers: Vec::new(),
                imports: Vec::new(),
                object,
            });
        }
    }
    Ok(found)
}

/// One native translation unit, and what compiles it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct NativeSource {
    /// The directory it belongs to: a package's `native:` directory, or a
    /// checked-out library's root. On the include path of everything that
    /// compiles against it.
    directory: Utf8PathBuf,
    path: Utf8PathBuf,
    /// The Swift module a `.swift` among them is compiled into: the
    /// directory's name, or the library's.
    module: String,
    /// Where else its `#import`s are found: a pod's header maps.
    include: Vec<Utf8PathBuf>,
    /// Its module's public Objective-C headers, where a library has them:
    /// what the module's Swift, where it has Swift too, sees as its own.
    headers: Vec<Utf8PathBuf>,
    /// The C and Objective-C modules of the same resolution its module
    /// depends on, by name with their public headers: what its Swift imports
    /// (`NativeModule::clang_dependencies`).
    imports: Vec<(String, Vec<Utf8PathBuf>)>,
    /// Its object, relative to the product's directory: a package's own
    /// source's is its file's name, and a library's is under the library's
    /// name, at its path in the library, so two pods' `Utils.m` are two
    /// objects.
    object: Utf8PathBuf,
}

/// Whether `path` is a source this build compiles for `target`: C anywhere,
/// and Objective-C and Swift, which the Swift toolchain here builds for
/// Apple's platforms only -- refused by name elsewhere rather than left out,
/// which would leave their symbols to a link error.
fn compiled_here(path: &Utf8Path, target: &nts_build::config::Target, owner: &str) -> Result<bool> {
    match path.extension() {
        Some("c") => Ok(true),
        Some("m" | "swift") if matches!(target.os.as_str(), "macos" | "ios") => Ok(true),
        Some(language @ ("m" | "swift")) => bail!(
            "{path} is {}, which builds for macOS and iOS here, and `{owner}` is compiled for {}: \
             name the targets the directory is for with `targets` in its `sources` entry",
            if language == "m" {
                "Objective-C"
            } else {
                "Swift"
            },
            target.id
        ),
        _ => Ok(false),
    }
}

/// The sources of the libraries a resolver checked out -- every one beneath
/// each library's root, since a pod keeps them in directories of its own --
/// compiled against the library's header maps, each library's Swift one
/// module of its name.
fn module_sources(
    modules: &[nts_build::dependencies::NativeModule],
    target: &nts_build::config::Target,
) -> Result<Vec<NativeSource>> {
    let mut found = Vec::new();
    for module in modules {
        for path in module.source_files() {
            if compiled_here(&path, target, &module.name)? {
                let relative = path.strip_prefix(&module.sources).unwrap_or(&path);
                let object = Utf8PathBuf::from(&module.name).join(format!("{relative}.o"));
                let (include, headers) = (module.include.clone(), module.headers.clone());
                let imports = module
                    .clang_dependencies(modules)
                    .into_iter()
                    .map(|dependency| (dependency.name.clone(), dependency.headers.clone()))
                    .collect();
                found.push(NativeSource {
                    directory: module.sources.clone(),
                    path,
                    module: module.name.clone(),
                    include,
                    headers,
                    imports,
                    object,
                });
            }
        }
    }
    found.sort();
    Ok(found)
}

/// Emit, package and report one JVM product.
///
/// Lifted out of `build` rather than inlined there because the three JVM kinds
/// diverge after packaging while the C ones do not -- and a `match` inside a
/// `match` inside the product-and-target loop reads as one shape when it is
/// two.
#[allow(clippy::too_many_arguments)]
fn build_jvm(
    name: &str,
    product: &nts_build::config::Product,
    out: &Utf8Path,
    target: &nts_build::config::Target,
    tsconfig: &Utf8Path,
    emission: Emission<'_>,
    config_roots: &[Utf8PathBuf],
    sdk: Option<&AndroidSdk>,
    needs: &nts_build::dependencies::Resolution,
) -> Result<build_manifest::Refusals> {
    let wrote = emit_jvm(tsconfig, Some(out), false, emission)?;
    let initializes = wrote.initializes;
    // **Compiled before the classes are packaged, because the artifact would
    // not say it was missing.** A JVM target's `native:` roots are Java, and
    // they are the half the program calls into -- an artifact built without
    // them links and then dies at the first call across the boundary with a
    // `NoClassDefFoundError`.
    //
    // It reads the *declared* roots and not `native_sources`, which collects
    // `.c` files: a package contributing a directory of Java produces an empty
    // list there and reads as having no native code at all.
    let java = compile_java_roots(name, config_roots, target, sdk, out, &needs.classpath)?;
    if !java.is_empty() {
        println!(
            "  compiled {} Java package(s) in: {}",
            java.len(),
            java.join(", ")
        );
    }
    let classes = package_jvm(name, product, out, &java)?;
    match product.kind.as_str() {
        // **An AAR carries its dependencies in `libs/`, an APK dexes them in.**
        // Both were refused this morning on the argument that no fixture in the
        // tree has a runtime-scoped pin, so the packaging would be untested --
        // which was true of the *fixtures* and not of the *tools*: `d8` is here
        // and a real jar is buildable, so the path can be exercised for real.
        // A refusal kept because the inputs were hard to make is a different
        // thing from one kept because the output cannot be checked.
        "aar" => {
            println!(
                "  {}",
                package_aar(
                    name,
                    product,
                    out,
                    &classes,
                    target,
                    tsconfig,
                    &needs.classpath
                )?
            );
            if !needs.classpath.is_empty() {
                println!("  with {} pinned jar(s) in libs/", needs.classpath.len());
            }
        }
        // **Not every JVM application is an APK.** `t.android` and `t.jvm` are
        // the same backend and different platforms, and only one of them has a
        // container that needs an SDK.
        "application" | "executable" if target.os != "android" => {
            println!(
                "  {}",
                package_runnable_jar(name, out, &classes, initializes, &needs.classpath)?
            );
            if !needs.classpath.is_empty() {
                println!(
                    "  with {} pinned dependency jar(s) inside it",
                    needs.classpath.len()
                );
            }
        }
        "application" | "executable" => {
            let sdk = sdk.expect("an APK's SDK is resolved before the emitter runs");
            println!(
                "  {}",
                package_apk(
                    name,
                    product,
                    out,
                    &classes,
                    target,
                    tsconfig,
                    sdk,
                    config_roots,
                    &needs.classpath,
                )?
            );
            if !needs.classpath.is_empty() {
                println!(
                    "  with {} pinned jar(s) dexed into it",
                    needs.classpath.len()
                );
            }
            println!(
                "  signed with the debug key at {}, which is not a release key",
                out.join("debug.keystore")
            );
            // **Said because the directory name implies otherwise.** A product
            // declaring `arch: ["aarch64", "armv7"]` gets one build per target
            // and, with no native code in it, the two dex files are byte for
            // byte the same -- checked, not assumed. Per-ABI APKs exist to
            // carry `lib/<abi>/`, and an APK that carries none is one program
            // under two names. A JVM target whose packages declare native
            // roots refuses above, so today that is every APK this builds.
            println!("  no native libraries, so every `arch` of it is the same program");
        }
        _ => {
            println!("  {classes}");
            println!("  {}", out.join(RUNTIME_JAR));
        }
    }
    Ok(wrote.omissions)
}

/// Emit, compile and link one product on the C backend, and say what it lost.
///
/// Returns the number of functions the lowering refused, which the caller adds
/// to the build's running total.
///
/// **Lifted out of `build` because that function passed a hundred lines**, and
/// the half that came out is the half with a backend in it -- deciding *which*
/// products and targets to build is a different job from rendering one of them.
#[allow(clippy::too_many_arguments)]
fn build_c(
    name: &str,
    product: &nts_build::config::Product,
    out: &Utf8Path,
    target: &nts_build::config::Target,
    tsconfig: &Utf8Path,
    emission: Emission<'_>,
    native: &[NativeSource],
    cache_dir: Option<&Utf8Path>,
    needs: &nts_build::dependencies::Resolution,
    tools: Toolchain,
) -> Result<build_manifest::Refusals> {
    let mut report = EmissionReport::live();
    let input = EmissionInput::open(tsconfig, emission, &mut report)?;
    // What the program's bindings name (`@ntsPackage`), beside the project's
    // own dependencies: what it compiles and links against -- and so whether
    // GLib's loop is there to drive it, which preparing it needs to know. A
    // program on GTK's bindings gets that loop without naming gtk4.
    let packages: Vec<(String, String)> = input
        .raw
        .native_packages()
        .iter()
        .map(|package| (package.name.clone(), package.module.clone()))
        .collect();
    let needs = &needs.with_packages(&packages)?;
    let wrote = emit_c_opened(
        input,
        Some(out),
        Emission {
            host: providers::event_loop(target, needs, emission.shape == Shape::Executable)?,
            abi: native_abi(&target.os, target.arch.as_deref().unwrap_or(host_arch())),
            ..emission
        },
        &mut report,
    )?;
    let artifact = link_c(
        name, product, out, &wrote, native, cache_dir, target, needs, tools,
    )?;
    println!("  {artifact}");
    let shipped: Vec<Utf8PathBuf> = vendored_frameworks(needs, target)?
        .into_iter()
        .filter(|framework| framework.dynamic)
        .map(|framework| framework.slice)
        .collect();
    if is_macos_application(product, target) {
        println!(
            "  {}",
            package_macos_app(name, product, &artifact, target, &shipped)?
        );
    }
    if is_ios_application(product, target) {
        println!(
            "  {}",
            package_ios_app(name, product, &artifact, target, &shipped)?
        );
    }
    // Named here as well as on stderr, because a build whose last line is
    // `1 artifact(s)` has told the reader the opposite of what happened.
    if wrote.refused > 0 {
        println!(
            "  {} function(s) refused and are absent from it; each is named above",
            wrote.refused
        );
    }
    Ok(wrote.omissions)
}

/// Header paths shared by generated program compilation and binding witnesses.
/// The output directory contains generated headers; native roots and selected
/// dependency settings supply the remaining declared inputs.
fn program_includes(
    out: &Utf8Path,
    native: &[NativeSource],
    napi: Option<&Utf8Path>,
    cflags: &[String],
) -> Vec<String> {
    let mut flags = vec!["-I".to_owned(), out.to_string()];
    for source in native {
        flags.push("-I".to_owned());
        flags.push(source.directory.to_string());
    }
    if let Some(napi) = napi {
        flags.push("-I".to_owned());
        flags.push(napi.to_string());
    }
    flags.extend(cflags.iter().cloned());
    flags
}

/// The compiler, and what every translation unit is compiled with.
///
/// **A bundle rather than three more parameters.** `cache`, `tools` and
/// `cflags` travel together to every compile in this file and answer one
/// question between them -- which compiler, with which flags, reusing which
/// objects. They were passed separately until a dependency's include path made
/// it three, at which point the count was the signal rather than the cause.
struct Compiling<'a> {
    cache: &'a ObjectCache,
    tools: &'a Toolchain,
    /// A resolved dependency's include paths. Empty when nothing is claimed.
    cflags: &'a [String],
}

/// Compile the translation units the emitter wrote.
///
/// Lifted out of `link_c` because that function was over a hundred lines and
/// clippy says so: deciding *what* to compile and deciding *how to link it* are
/// two steps, and the flags below belong to the first.
#[allow(clippy::too_many_arguments)]
fn compile_program(
    name: &str,
    out: &Utf8Path,
    sources: &[String],
    native: &[NativeSource],
    pic: bool,
    napi: Option<&Utf8Path>,
    with: &Compiling<'_>,
    objects: &mut Vec<Utf8PathBuf>,
) -> Result<()> {
    let pic_flags = with.tools.owned_pic_flags(pic)?;
    for source in sources {
        let object = out.join(format!("{source}.o"));
        // An LLVM module has no headers to find and no C to read a define:
        // the code generation flags, and nothing that would warn unused.
        if source == PROGRAM_IR_NAME {
            let from = out.join(source);
            let mut arguments: Vec<String> = nts_codegen_common::compile_flags::OPTIMIZE
                .iter()
                .chain(&[
                    "-ffunction-sections",
                    "-fdata-sections",
                    "-Wno-override-module",
                ])
                .map(|flag| (*flag).to_owned())
                .collect();
            if pic {
                arguments.push("-fPIC".to_owned());
            }
            arguments.extend(pic_flags.iter().cloned());
            if with.tools.lto {
                arguments.extend(lto_flags());
            }
            arguments.extend(with.tools.cpu.iter().cloned());
            arguments.extend([
                "-c".to_owned(),
                from.to_string(),
                "-o".to_owned(),
                object.to_string(),
            ]);
            compile_one(
                with.cache,
                with.tools,
                out,
                &from,
                &object,
                &arguments,
                &format!("compiling {source} for `{name}`"),
            )?;
            objects.push(object);
            continue;
        }
        // `--gc-sections` is not a micro-optimisation, and the numbers are
        // `write_standalone`'s own: the Unicode tables are one library's worth
        // of data of which a program uses the part it calls, and the linker is
        // what knows which part. Measured there at 81 KB linked whole against
        // 10 KB after stripping, and a `hello` with no Unicode at all from
        // 81 KB to 16 KB, because most of the runtime is unreachable from any
        // one program. It needs the two `-f` flags at compile time to have
        // sections to drop.
        let mut arguments: Vec<String> = ["-std=c11"]
            .iter()
            .chain(nts_codegen_common::compile_flags::OPTIMIZE)
            .chain(&["-ffunction-sections", "-fdata-sections"])
            .map(|flag| (*flag).to_owned())
            .collect();
        if pic {
            arguments.push("-fPIC".to_owned());
        }
        arguments.extend(pic_flags.iter().cloned());
        if with.tools.lto {
            arguments.extend(lto_flags());
        }
        arguments.extend(with.tools.cpu.iter().cloned());
        // **The runtime's provider has to be the lowering's.** `--rc` made
        // lowering insert every retain and release, and the runtime was then
        // compiled without the define. Its `nts_free_block` is a no-op there,
        // so a `--rc` build counted everything and freed nothing, silently.
        // Every unit gets the define, because `nts_runtime.h` reads it too.
        //
        // `emit-c --rc` still prints the define instead of passing it: there
        // the caller compiles the C, and the note is that interface.
        if selected_provider() == hir::Memory::ReferenceCounting {
            arguments.push("-DNTS_PROVIDER_RC".to_owned());
        }
        arguments.extend(program_includes(out, native, napi, with.cflags));
        let from = out.join(source);
        arguments.extend([
            "-c".to_owned(),
            from.to_string(),
            "-o".to_owned(),
            object.to_string(),
        ]);
        compile_one(
            with.cache,
            with.tools,
            out,
            &from,
            &object,
            &arguments,
            &format!("compiling {source} for `{name}`"),
        )?;
        objects.push(object);
    }
    Ok(())
}

/// Compile the Java a target's packages contribute, into the artifact.
///
/// **The library Java never references the emitted classes, which is what makes
/// the ordering simple.** Measured rather than assumed: across
/// `tests/interop/java-from-ts` and `android-shape`, every `.java` in a
/// declared root has zero `nts.gen` references -- the files that do are test
/// consumers living outside any root. So a root compiles against the platform
/// and the runtime, and nothing here has to be built twice.
///
/// The emitted classes are on the classpath anyway, because they exist by now
/// and a root that *did* call back into TypeScript would otherwise fail for a
/// reason the message could not name.
///
/// Returns the top-level package directories it produced, which is what
/// `package_jvm` has to add to the archive: it packages `nts` and nothing else,
/// so a `com/example` compiled beside it would be absent from the artifact and
/// present in the build directory -- the shape that looks like it worked.
fn compile_java_roots(
    name: &str,
    config_roots: &[Utf8PathBuf],
    target: &nts_build::config::Target,
    sdk: Option<&AndroidSdk>,
    out: &Utf8Path,
    depends: &[Utf8PathBuf],
) -> Result<Vec<String>> {
    let declared = declared_native_roots(config_roots, target);
    if declared.is_empty() {
        return Ok(Vec::new());
    }
    let mut sources: Vec<Utf8PathBuf> = Vec::new();
    for root in &declared {
        let root = Utf8Path::new(root);
        let mut found = java_files(root)?;
        if found.is_empty() {
            // **Refused rather than skipped.** A root declared for a JVM target
            // that holds no Java is contributing something this does not
            // compile -- Kotlin, a `.so`, a `.kt` beside the `.java` somebody
            // meant to add -- and the artifact would be missing it with nothing
            // said. `native_sources` would also report nothing here, because it
            // collects `.c`, so the silence is doubled.
            bail!(
                "product `{name}` targets {} and `{root}` is declared for it, but holds \
                 no `.java`. On this backend a native root is Java; a root of anything \
                 else is not compiled into the artifact and this will not ship one that \
                 is missing it",
                target.id
            )
        }
        sources.append(&mut found);
    }

    let mut classpath = vec![out.to_string(), out.join(RUNTIME_JAR).to_string()];
    if let Some(sdk) = sdk {
        classpath.push(sdk.platform_jar.to_string());
    }
    // The jars a package pinned. On the compile classpath because the Java a
    // package contributes is what calls into them -- the emitted classes do
    // not, since nothing in HIR can name a type this compiler did not read.
    classpath.extend(depends.iter().map(ToString::to_string));
    let mut javac = nts_codegen_jvm::toolchain::command("javac");
    javac
        .arg("--release")
        .arg("8")
        .arg("-nowarn")
        .arg("-classpath")
        .arg(classpath.join(":"))
        .arg("-d")
        .arg(out.as_str());
    for file in &sources {
        javac.arg(file.as_str());
    }
    run_tool(javac, "javac", "compile the Java a package contributes")?;

    // The top-level directory of each compiled class, read from the *package*
    // the file declares rather than from its path: a root is a directory a
    // config named, and `native/android/com/example/ui` names a package four
    // segments in, so the path says nothing about where `com` begins.
    let mut packages: Vec<String> = Vec::new();
    for file in &sources {
        let text = std::fs::read_to_string(file).with_context(|| format!("reading {file}"))?;
        let Some(first) = text
            .lines()
            .map(str::trim)
            .find_map(|line| line.strip_prefix("package ")?.split(';').next())
            .and_then(|declared| declared.trim().split('.').next().map(str::to_owned))
        else {
            continue;
        };
        if !packages.contains(&first) {
            packages.push(first);
        }
    }
    packages.sort();
    Ok(packages)
}

/// Every `.java` under a root, at any depth, because a package is directories.
fn java_files(root: &Utf8Path) -> Result<Vec<Utf8PathBuf>> {
    let mut found = Vec::new();
    let Ok(listing) = std::fs::read_dir(root) else {
        return Ok(found);
    };
    for item in listing.flatten() {
        let path = Utf8PathBuf::from_path_buf(item.path())
            .map_err(|bad| anyhow!("{} is not UTF-8", bad.display()))?;
        if path.is_dir() {
            found.append(&mut java_files(&path)?);
        } else if path.extension() == Some("java") {
            found.push(path);
        }
    }
    found.sort();
    Ok(found)
}

/// The native roots a target's packages *declare*, whether or not they hold C.
///
/// **Declared, not discovered, and the difference is the whole point.**
/// `native_sources` collects `.c` files, because that is what the C backend
/// compiles -- so a package contributing a directory of Java for `android-29`
/// produces an empty list there and reads as "no native code". On the JVM
/// backend that is exactly backwards: the roots are Java and JNI, they are the
/// half the program calls into, and an artifact built without them is missing
/// something no file extension in this tree announces.
fn declared_native_roots(
    config_roots: &[Utf8PathBuf],
    target: &nts_build::config::Target,
) -> Vec<String> {
    let mut found = Vec::new();
    for config_path in config_roots {
        let package = config_path.parent().unwrap_or_else(|| Utf8Path::new("."));
        let Ok(resolved) = nts_build::config::resolve(config_path) else {
            continue;
        };
        for entry in &resolved.native {
            if entry.covers(&target.id, target.minimum_version.as_deref()) {
                found.push(package.join(&entry.dir).to_string());
            }
        }
    }
    found.sort();
    found
}

/// Whether a product is packaged as a macOS application bundle: an
/// `application`, as `app.macos(...)` makes, rather than an `executable`.
fn is_macos_application(
    product: &nts_build::config::Product,
    target: &nts_build::config::Target,
) -> bool {
    product.kind == "application" && target.os == "macos"
}

/// Whether a product is packaged as an iOS application bundle, which the
/// simulator installs and launches by its identifier.
fn is_ios_application(
    product: &nts_build::config::Product,
    target: &nts_build::config::Target,
) -> bool {
    product.kind == "application" && target.os == "ios"
}

/// A bundle's identifier is the product's `id`, and one is refused without it,
/// before anything is written: `CFBundleIdentifier` is what the system files an
/// application's preferences, permissions and notifications under, and an
/// invented one collides with somebody else's.
fn refuse_unidentified_bundle(
    name: &str,
    product: &nts_build::config::Product,
    target: &nts_build::config::Target,
) -> Result<()> {
    if is_ios_application(product, target) && product.application_id.is_none() {
        bail!(
            "product `{name}` is an iOS application and declares no `id`. The simulator \
             installs and launches an application by its `CFBundleIdentifier`, and this \
             cannot invent one. Add `id: \"com.example.{name}\"` to the product"
        );
    }
    if is_macos_application(product, target) && product.application_id.is_none() {
        bail!(
            "product `{name}` is a macOS application and declares no `id`. Its bundle's \
             `CFBundleIdentifier` is what macOS keys its preferences, permissions and \
             notifications on, and this cannot invent one. Add `id: \"com.example.{name}\"` \
             to the product, or make it `kind: \"executable\"` for a bare program"
        );
    }
    Ok(())
}

/// A macOS application is a bundle: `<name>.app/Contents/MacOS/<name>`, and an
/// `Info.plist` saying which file that is and what the application is called.
///
/// Run bare, an `AppKit` program is a process and not an application: it has no
/// bundle identifier, `NSBundle.mainBundle` finds nothing, and Launch Services
/// (`open`, the Dock, Finder) does not know it. The executable is copied in and
/// also left where it was linked, which is where the tests run it from.
///
/// Only what the configuration states goes in: no version keys, because the
/// product declares no version, and a bundle claiming `1.0` says something
/// nobody decided.
fn package_macos_app(
    name: &str,
    product: &nts_build::config::Product,
    executable: &Utf8Path,
    target: &nts_build::config::Target,
    frameworks: &[Utf8PathBuf],
) -> Result<Utf8PathBuf> {
    let id = product
        .application_id
        .as_deref()
        .context("checked by `refuse_unidentified_bundle`")?;
    let bundle = executable
        .parent()
        .unwrap_or_else(|| Utf8Path::new("."))
        .join(format!("{name}.app"));
    if bundle.exists() {
        std::fs::remove_dir_all(&bundle).with_context(|| format!("removing the old {bundle}"))?;
    }
    let binaries = bundle.join("Contents/MacOS");
    std::fs::create_dir_all(&binaries).with_context(|| format!("creating {binaries}"))?;
    std::fs::copy(executable, binaries.join(name))
        .with_context(|| format!("copying {executable} into {bundle}"))?;
    copy_bundle(
        &executable
            .parent()
            .unwrap_or_else(|| Utf8Path::new("."))
            .join("notices"),
        &bundle.join("Contents/Resources/notices"),
    )?;
    // The dynamic frameworks it loads, where an application keeps them.
    for framework in frameworks {
        copy_bundle(
            framework,
            &bundle
                .join("Contents/Frameworks")
                .join(framework.file_name().unwrap_or("vendored.framework")),
        )?;
    }
    let escaped = |text: &str| {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    let mut keys = vec![
        (
            "CFBundleExecutable",
            format!("<string>{}</string>", escaped(name)),
        ),
        (
            "CFBundleIdentifier",
            format!("<string>{}</string>", escaped(id)),
        ),
        (
            "CFBundleInfoDictionaryVersion",
            "<string>6.0</string>".to_owned(),
        ),
        (
            "CFBundleName",
            format!("<string>{}</string>", escaped(name)),
        ),
        ("CFBundlePackageType", "<string>APPL</string>".to_owned()),
        ("NSHighResolutionCapable", "<true/>".to_owned()),
        (
            "NSPrincipalClass",
            "<string>NSApplication</string>".to_owned(),
        ),
    ];
    if let Some(minimum) = &target.minimum_version {
        keys.push((
            "LSMinimumSystemVersion",
            format!("<string>{}</string>", escaped(minimum)),
        ));
    }
    let mut plist = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n",
    );
    for (key, value) in keys {
        let _ = writeln!(plist, "  <key>{key}</key>\n  {value}");
    }
    plist.push_str("</dict>\n</plist>\n");
    let info = bundle.join("Contents/Info.plist");
    std::fs::write(&info, plist).with_context(|| format!("writing {info}"))?;
    Ok(bundle)
}

/// An iOS application is a flat bundle: `<name>.app/<name>` beside its
/// `Info.plist`, which the simulator installs (`simctl install`) and launches
/// by its identifier. Unlike a macOS bundle it has no `Contents`.
///
/// `CFBundleVersion` is the one key the product does not state, and it is
/// here because the simulator refuses to install a bundle without one: `1`,
/// the version of an application nobody has versioned.
fn package_ios_app(
    name: &str,
    product: &nts_build::config::Product,
    executable: &Utf8Path,
    target: &nts_build::config::Target,
    frameworks: &[Utf8PathBuf],
) -> Result<Utf8PathBuf> {
    let id = product
        .application_id
        .as_deref()
        .context("checked by `refuse_unidentified_bundle`")?;
    let bundle = executable
        .parent()
        .unwrap_or_else(|| Utf8Path::new("."))
        .join(format!("{name}.app"));
    if bundle.exists() {
        std::fs::remove_dir_all(&bundle).with_context(|| format!("removing the old {bundle}"))?;
    }
    std::fs::create_dir_all(&bundle).with_context(|| format!("creating {bundle}"))?;
    std::fs::copy(executable, bundle.join(name))
        .with_context(|| format!("copying {executable} into {bundle}"))?;
    copy_bundle(
        &executable
            .parent()
            .unwrap_or_else(|| Utf8Path::new("."))
            .join("notices"),
        &bundle.join("notices"),
    )?;
    for framework in frameworks {
        copy_bundle(
            framework,
            &bundle
                .join("Frameworks")
                .join(framework.file_name().unwrap_or("vendored.framework")),
        )?;
    }
    let escaped = |text: &str| {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    let mut keys = vec![
        (
            "CFBundleExecutable",
            format!("<string>{}</string>", escaped(name)),
        ),
        (
            "CFBundleIdentifier",
            format!("<string>{}</string>", escaped(id)),
        ),
        (
            "CFBundleInfoDictionaryVersion",
            "<string>6.0</string>".to_owned(),
        ),
        (
            "CFBundleName",
            format!("<string>{}</string>", escaped(name)),
        ),
        ("CFBundlePackageType", "<string>APPL</string>".to_owned()),
        ("CFBundleVersion", "<string>1</string>".to_owned()),
        (
            "CFBundleSupportedPlatforms",
            "<array><string>iPhoneSimulator</string></array>".to_owned(),
        ),
        ("LSRequiresIPhoneOS", "<true/>".to_owned()),
        // A launch screen, even an empty one, is what makes the window the
        // whole screen rather than the letterboxed size of an old iPhone.
        ("UILaunchScreen", "<dict/>".to_owned()),
        (
            "UIDeviceFamily",
            "<array><integer>1</integer><integer>2</integer></array>".to_owned(),
        ),
    ];
    if let Some(minimum) = &target.minimum_version {
        keys.push((
            "MinimumOSVersion",
            format!("<string>{}</string>", escaped(minimum)),
        ));
    }
    let mut plist = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n",
    );
    for (key, value) in keys {
        let _ = writeln!(plist, "  <key>{key}</key>\n  {value}");
    }
    plist.push_str("</dict>\n</plist>\n");
    let info = bundle.join("Info.plist");
    std::fs::write(&info, plist).with_context(|| format!("writing {info}"))?;
    Ok(bundle)
}

/// A binary framework a library ships, as one target links it.
struct Vendored {
    /// The `.framework` the target's slice is.
    slice: Utf8PathBuf,
    /// Whether the program loads it at run time -- a dynamic library inside
    /// -- and so ships it; a static one is linked in and is not needed after.
    dynamic: bool,
}

/// The binary frameworks the program's libraries ship, each as `target`
/// links it: the slice of an `.xcframework` that fits its platform and
/// architecture (`xcframework::framework_for`).
fn vendored_frameworks(
    needs: &nts_build::dependencies::Resolution,
    target: &nts_build::config::Target,
) -> Result<Vec<Vendored>> {
    let arch = target.arch.as_deref().unwrap_or(host_arch());
    let slice = xcframework::Slice {
        platform: &target.os,
        simulator: target.os == "ios",
        arch: if arch == "aarch64" { "arm64" } else { arch },
    };
    let mut vendored = Vec::new();
    for framework in needs.native.iter().flat_map(|library| &library.frameworks) {
        let chosen = xcframework::framework_for(framework, slice)?;
        let dynamic = framework_is_dynamic(&chosen)?;
        vendored.push(Vendored {
            slice: chosen,
            dynamic,
        });
    }
    Ok(vendored)
}

/// A library's binary frameworks, as the link names them: each slice's
/// directory searched and the framework linked -- whichever resolver found
/// it: a pod's xcconfig names it too, and a `SwiftPM` binary target is named
/// by nothing else, so a program that shipped `Buzz.framework` beside itself
/// without linking it failed at launch, "class 'Buzz' not found" -- and the
/// places a dynamic one is loaded from: beside a bare program, and inside a
/// macOS or an iOS application.
fn vendored_link_flags(vendored: &[Vendored]) -> Vec<String> {
    let mut flags: Vec<String> = Vec::new();
    for framework in vendored {
        if let (Some(dir), Some(name)) = (framework.slice.parent(), framework.slice.file_stem()) {
            flags.extend([format!("-F{dir}"), "-framework".to_owned(), name.to_owned()]);
        }
    }
    if vendored.iter().any(|framework| framework.dynamic) {
        flags.extend(
            [
                "@executable_path",
                "@executable_path/../Frameworks",
                "@executable_path/Frameworks",
            ]
            .map(|rpath| format!("-Wl,-rpath,{rpath}")),
        );
    }
    flags
}

/// A dynamic framework a library ships, copied beside the program, which
/// loads it from there (`@executable_path`); an application's packaging
/// copies it into the bundle.
fn ship_vendored(vendored: &[Vendored], out: &Utf8Path) -> Result<()> {
    for framework in vendored.iter().filter(|framework| framework.dynamic) {
        copy_bundle(
            &framework.slice,
            &out.join(framework.slice.file_name().unwrap_or("vendored.framework")),
        )?;
    }
    Ok(())
}

/// Whether a `.framework`'s binary is a dynamic library: a Mach-O file, where
/// a static framework's is an `ar` archive (`!<arch>`). The binary is the
/// framework's name, at its top or, in a macOS framework's versioned layout,
/// linked from there.
fn framework_is_dynamic(framework: &Utf8Path) -> Result<bool> {
    let name = framework.file_stem().context("a framework with no name")?;
    let binary = framework.join(name);
    let mut magic = [0u8; 8];
    let mut file = std::fs::File::open(&binary)
        .with_context(|| format!("reading {binary}, the framework's binary"))?;
    std::io::Read::read_exact(&mut file, &mut magic)
        .with_context(|| format!("reading {binary}"))?;
    Ok(&magic != b"!<arch>\n")
}

/// `from` copied to `to` as it is, links as links: a macOS framework's
/// versioned layout is made of them (`Beep -> Versions/Current/Beep`).
fn copy_bundle(from: &Utf8Path, to: &Utf8Path) -> Result<()> {
    if to.exists() {
        std::fs::remove_dir_all(to).with_context(|| format!("removing the old {to}"))?;
    }
    std::fs::create_dir_all(to).with_context(|| format!("creating {to}"))?;
    for entry in std::fs::read_dir(from).with_context(|| format!("reading {from}"))? {
        let entry = entry?;
        let source = Utf8PathBuf::from_path_buf(entry.path())
            .map_err(|bad| anyhow!("{} is not UTF-8", bad.display()))?;
        let destination = to.join(source.file_name().unwrap_or_default());
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            #[cfg(unix)]
            std::os::unix::fs::symlink(std::fs::read_link(&source)?, &destination)
                .with_context(|| format!("linking {destination}"))?;
        } else if kind.is_dir() {
            copy_bundle(&source, &destination)?;
        } else {
            std::fs::copy(&source, &destination).with_context(|| format!("copying {source}"))?;
        }
    }
    Ok(())
}

/// Stop at a product kind whose packaging is not built, rather than near it.
///
/// **The kind and the backend together**, because neither decides alone: an
/// `application` is an executable on the C backend and an APK on the JVM one,
/// and the second has no packaging here. What the classes contain is right in
/// both cases; what is missing is the container, and a container of the wrong
/// format under the right name is the worst of the three outcomes.
fn refuse_unpackaged(name: &str, kind: &str, target: &nts_build::config::Target) -> Result<()> {
    let jvm = target.backend == "jvm";
    match (kind, jvm) {
        // Everything with a packaging path below, native and JVM alike.
        (
            "shared-library" | "static-library" | "node-addon" | "application" | "executable",
            false,
        )
        | ("jar" | "aar" | "application" | "executable", true) => Ok(()),
        // **Two facts, and the message used to conflate them.** It said "Not
        // available here", which reads as a limitation of this machine -- and
        // it is unconditional, so on a Mac with the toolchain installed it
        // would have said the same thing about a build that was refused for a
        // different reason entirely. Whether `xcodebuild` is present and
        // whether this can drive it are separate questions and get separate
        // clauses.
        ("xcframework", _) => bail!(
            "product `{name}` is an XCFramework. Assembling one is \
             `xcodebuild -create-xcframework` over a framework per platform slice, and \
             this build does not run it yet{}. Declare the slices as `shared-library` \
             products and assemble them yourself, or ship a `.dylib`",
            if std::process::Command::new("xcodebuild")
                .arg("-version")
                .output()
                .is_ok_and(|seen| seen.status.success())
            {
                ""
            } else {
                " -- and `xcodebuild` is not on this machine either, so the slices \
                 have to be assembled on a Mac"
            }
        ),
        // **Which side of the backend split it is on, because the kinds are not
        // one set.** This said "no packaging for `{other}`" whatever the reason,
        // and the reachable case is a kind that *is* packaged -- for the other
        // backend. `aar` on a native target was told an AAR cannot be built,
        // when what is true is that an AAR is a JVM artifact and this product's
        // target is not.
        (kind @ ("jar" | "aar"), false) => bail!(
            "product `{name}` has kind `{kind}`, which is a JVM artifact, and it targets \
             {} on the {} backend. Give it a JVM target -- `target.jvm(...)` or \
             `target.android(...)` -- or choose a kind this target can carry: \
             shared-library, static-library, executable, application, node-addon",
            target.id,
            target.backend
        ),
        (kind @ ("shared-library" | "static-library" | "node-addon"), true) => bail!(
            "product `{name}` has kind `{kind}`, which is a native artifact, and it \
             targets {} on the JVM backend. Give it a native target -- \
             `target.linux(...)`, `target.macos(...)`, `target.windows(...)` -- or \
             choose a kind the JVM carries: jar, aar, executable, application",
            target.id
        ),
        (other, _) => bail!(
            "product `{name}` has kind `{other}`, which is not one this build knows. \
             The kinds are shared-library, static-library, executable, application, \
             node-addon, jar, aar and xcframework"
        ),
    }
}

/// The runtime `emit-jvm` places beside the classes it writes.
///
/// **Asked of the emitter rather than spelled again.** This was its own
/// `"nts-runtime.jar"`, identical to `nts_codegen_jvm::RUNTIME_JAR_NAME` --
/// which is the name the emitter actually *writes*, three lines from where this
/// packaged what it *reads*. One fact with two owners: rename it there and `d8`
/// would look for a file that is not there, reporting a path nobody typed.
const RUNTIME_JAR: &str = nts_codegen_jvm::RUNTIME_JAR_NAME;

const REPRODUCIBLE_JAR_DATE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../runtime/jvm/jar-date.txt"
));

/// Use the runtime jar's fixed entry date for every JVM archive we create.
fn create_jar() -> std::process::Command {
    let mut command = nts_codegen_jvm::toolchain::command("jar");
    command
        .arg("--create")
        .arg(format!("--date={}", REPRODUCIBLE_JAR_DATE.trim()));
    command
}

/// Package the emitted classes into the jar the product names.
///
/// **Two artifacts, not one, and the choice is deliberate.**
/// `apps/java-desktop-brownfield` states it: the runtime jar is either shaded in
/// or declared as a dependency, "shading duplicates it when two nts libraries
/// meet in one application; declaring it makes the consumer resolve a second
/// artifact. Neither is free and the choice is not made." So both are reported
/// and neither is hidden inside the other, which is the option that can still
/// become either.
///
/// **Refuses a package it cannot produce.** `javaPackage` has had no reader
/// since it was written, and `codegen/jvm` hardcodes `nts/gen` --
/// `docs/records/notebooks/jvm-interop.md` lists that under packaging gaps. A jar whose classes
/// are somewhere other than where its config says is an artifact that does not
/// match its own declaration, so a config asking for anything else is told what
/// it would have got rather than given it.
fn package_jvm(
    name: &str,
    product: &nts_build::config::Product,
    out: &Utf8Path,
    extra: &[String],
) -> Result<Utf8PathBuf> {
    let artifact = out.join(format!("{name}.jar"));
    let mut command = create_jar();
    command.arg("--file").arg(artifact.as_str());
    // **The root of the package the emitter wrote into, not the literal `nts`.**
    // This said `nts` and a product declaring `javaPackage: "com.acme.sdk"`
    // produced a jar with nothing in it: the classes were on disk under
    // `com/acme/sdk/` and the archive asked for a directory that no longer
    // existed. `jar` reports that as success, because `-C out nts` with no
    // `nts` is not an error it has a name for.
    //
    // `extra` is what a package's Java contributed. Naming the roots rather
    // than packaging the whole directory, because `out` also holds the runtime
    // jar, the staging directories and -- for an APK -- a signing key, and an
    // archive assembled by exclusion grows a new member every time something
    // else is written beside it.
    let emitted_root = product
        .java_package
        .as_deref()
        .and_then(|named| named.split('.').next())
        .unwrap_or("nts")
        .to_owned();
    for package in std::iter::once(&emitted_root).chain(extra) {
        command.arg("-C").arg(out.as_str()).arg(package);
    }
    let output = command.output().with_context(|| {
        format!("running `jar` to package `{name}`. It ships with the JDK; is one on PATH?")
    })?;
    if !output.status.success() {
        bail!(
            "packaging `{name}` failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(artifact)
}

/// Package an AAR: a zip with `classes.jar`, a manifest, and the consumer's
/// R8 rules.
///
/// **No Android SDK.** An AAR is a container the *consumer* dexes, so `d8`,
/// `aapt2` and the rest are their build's business and not this one's. `jar`
/// writes a zip, which is what an AAR is.
///
/// **The manifest is carried, not merged.** AGP has a manifest merger with a
/// specification and `runtime/jvm/web-platform/android/` already relies on it,
/// so the fragment a package declares becomes this AAR's `AndroidManifest.xml`
/// and the consumer's build merges it in. Several fragments for one target is a
/// refusal rather than a merge: two answers to which permissions a library
/// declares is a question only the config can settle, and reimplementing XML
/// merging would be a second answer to one the platform already gives.
///
/// A package declaring none gets the minimal manifest an AAR must still have.
fn package_aar(
    name: &str,
    product: &nts_build::config::Product,
    out: &Utf8Path,
    classes: &Utf8Path,
    target: &nts_build::config::Target,
    tsconfig: &Utf8Path,
    depends: &[Utf8PathBuf],
) -> Result<Utf8PathBuf> {
    let staged = out.join("aar");
    drop(std::fs::remove_dir_all(&staged));
    std::fs::create_dir_all(&staged).with_context(|| format!("creating {staged}"))?;
    std::fs::copy(classes, staged.join("classes.jar"))
        .with_context(|| format!("copying {classes} into the AAR"))?;

    // **`libs/` rather than shaded into `classes.jar`**, and for the same
    // reason the manifest is carried rather than merged: the *consumer* dexes
    // an AAR, so their build puts `libs/*.jar` on the classpath the way AGP
    // already does. Shading would duplicate the dependency wherever two
    // libraries carrying it meet in one application.
    if !depends.is_empty() {
        let libs = staged.join("libs");
        std::fs::create_dir_all(&libs).with_context(|| format!("creating {libs}"))?;
        for jar in depends {
            let named = jar.file_name().unwrap_or("dependency.jar");
            std::fs::copy(jar, libs.join(named))
                .with_context(|| format!("copying {jar} into the AAR's libs/"))?;
        }
    }

    let project = tsconfig.parent().unwrap_or_else(|| Utf8Path::new("."));
    let fragments = android_manifest_fragments(target, tsconfig);
    let manifest = staged.join("AndroidManifest.xml");
    match fragments.as_slice() {
        [] => std::fs::write(
            &manifest,
            "<!-- Generated by nts: the minimal manifest an AAR must carry. The \
             package declared no fragment. -->\n\
             <manifest xmlns:android=\"http://schemas.android.com/apk/res/android\" />\n",
        )
        .with_context(|| format!("writing {manifest}"))?,
        [one] => {
            std::fs::copy(project.join(&one.path), &manifest)
                .with_context(|| format!("copying {} into the AAR", one.path))?;
        }
        several => bail!(
            "product `{name}` has {} manifest fragments for {}. An AAR carries one \
             `AndroidManifest.xml`; which permissions a library declares is not \
             something this can merge for you",
            several.len(),
            target.id
        ),
    }

    if let Some(rules) = &product.consumer_proguard {
        std::fs::copy(project.join(rules), staged.join("proguard.txt"))
            .with_context(|| format!("copying {rules} into the AAR"))?;
    }

    let artifact = out.join(format!("{name}.aar"));
    let mut command = create_jar();
    command
        .arg("--file")
        .arg(artifact.as_str())
        .arg("-C")
        .arg(staged.as_str())
        .arg(".");
    let output = command
        .output()
        .context("running `jar` to package an AAR")?;
    if !output.status.success() {
        bail!(
            "packaging `{name}` failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(artifact)
}

/// The four Android SDK tools an APK needs, found once and named when absent.
///
/// **Found rather than configured.** Every one of these has exactly one
/// conventional location under the SDK root, and a config field naming a path
/// to `d8` would be a second statement of something `ANDROID_HOME` already
/// says. What a person can get wrong is having no SDK, or an SDK missing a
/// component -- both of which are one message naming the component and the
/// `sdkmanager` line that installs it.
struct AndroidSdk {
    build_tools: Utf8PathBuf,
    platform_jar: Utf8PathBuf,
}

impl AndroidSdk {
    fn tool(&self, name: &str) -> std::process::Command {
        nts_codegen_jvm::toolchain::command(self.build_tools.join(name))
    }
}

/// Newest first, so the search below takes the newest usable one.
///
/// Sorted numerically per component rather than lexically: `36.1.0` is newer
/// than `36.0.0` and both are newer than `9.0.0`, which a string sort gets
/// backwards on the last pair.
fn build_tools_versions(root: &Utf8Path) -> Vec<Utf8PathBuf> {
    let Ok(entries) = std::fs::read_dir(root.join("build-tools")) else {
        return Vec::new();
    };
    let mut found: Vec<(Vec<u64>, Utf8PathBuf)> = entries
        .filter_map(|entry| Utf8PathBuf::from_path_buf(entry.ok()?.path()).ok())
        .filter(|path| path.is_dir())
        .map(|path| {
            let parts = path
                .file_name()
                .unwrap_or_default()
                .split('.')
                .map(|part| part.parse().unwrap_or(0))
                .collect();
            (parts, path)
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().map(|(_, path)| path).collect()
}

/// The tools this packaging runs, in the order it runs them.
const APK_TOOLS: [&str; 3] = ["aapt2", "d8", "apksigner"];

fn android_sdk(name: &str, target: &nts_build::config::Target) -> Result<AndroidSdk> {
    // **A variable that is set and points nowhere is an error, and the one the
    // default guess must not paper over.** A stale `ANDROID_HOME` in a shell
    // profile is the likeliest way this goes wrong, and falling through to
    // `~/Android/Sdk` would build against an SDK the person did not name --
    // then report a missing component under a path they never typed. Absent is
    // not an error; unreadable is.
    let named = ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
        .into_iter()
        .find_map(|var| Some((var, std::env::var(var).ok().filter(|v| !v.is_empty())?)));
    let root = if let Some((var, value)) = named {
        let path = Utf8PathBuf::from(value);
        if !path.is_dir() {
            bail!(
                "product `{name}` is an APK and `{var}` is set to {path}, which is not a \
                 directory. Point it at an Android SDK, or unset it to look in \
                 ~/Android/Sdk"
            )
        }
        path
    } else {
        let guess =
            Utf8PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Android/Sdk");
        if !guess.is_dir() {
            bail!(
                "product `{name}` is an APK and no Android SDK was found. Set \
                 `ANDROID_HOME` to one, or install it at {guess}"
            )
        }
        guess
    };

    let versions = build_tools_versions(&root);
    // **The newest one that is complete, not simply the newest.** A partial
    // `build-tools` directory is an ordinary state -- an interrupted
    // `sdkmanager`, or a version installed for one tool -- and stopping at the
    // newest would refuse while a usable one sits beside it.
    let build_tools = versions
        .iter()
        .find(|dir| APK_TOOLS.iter().all(|tool| dir.join(tool).is_file()))
        .cloned();
    let build_tools = match (build_tools, versions.first()) {
        (Some(dir), _) => dir,
        (None, Some(newest)) => {
            let missing: Vec<&str> = APK_TOOLS
                .iter()
                .copied()
                .filter(|tool| !newest.join(tool).is_file())
                .collect();
            bail!(
                "product `{name}` is an APK and no complete `build-tools` was found \
                 under {root}. The newest, {}, is missing {}. Install a complete one \
                 with: sdkmanager \"build-tools;36.0.0\"",
                newest.file_name().unwrap_or_default(),
                missing.join(", ")
            )
        }
        (None, None) => bail!(
            "product `{name}` is an APK and {root} has no `build-tools` at all. \
             Install one with: sdkmanager \"build-tools;36.0.0\""
        ),
    };

    // **The target id *is* the platform directory name.** `t.android` builds it
    // as `android-${compileSdk}` and the SDK lays platforms out under the same
    // string, so this is a lookup rather than a translation -- and a target
    // whose surface the SDK does not have installed is the same fact as a
    // missing `android.jar`.
    let platform_jar = root.join("platforms").join(&target.id).join("android.jar");
    if !platform_jar.is_file() {
        bail!(
            "product `{name}` compiles against {} and {platform_jar} does not exist. \
             Install that platform with: sdkmanager \"platforms;{}\"",
            target.id,
            target.id
        )
    }
    Ok(AndroidSdk {
        build_tools,
        platform_jar,
    })
}

/// Run one SDK tool, naming it rather than the step when it fails.
fn run_tool(mut command: std::process::Command, tool: &str, what: &str) -> Result<()> {
    let output = command
        .output()
        .with_context(|| format!("running `{tool}` to {what}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        // `aapt2` reports on stdout and `apksigner` on stderr, so a message
        // taking only one of them is empty for half of these tools -- which is
        // the failure that reads as "it failed for no reason".
        bail!(
            "`{tool}` failed to {what}:\n{}{}",
            stderr.trim_end(),
            stdout.trim_end()
        );
    }
    Ok(())
}

/// The API level the artifact runs back to.
///
/// `minimumVersion` where the target declares one, which `t.android` always
/// does. A hand-written target literal need not, and the honest reading of "no
/// floor declared" is the surface it compiles against -- so the id's number,
/// which is `compileSdk`. That is minSdk == compileSdk, a legitimate
/// configuration, rather than a guess at a lower number nobody wrote down.
fn android_min_api(target: &nts_build::config::Target) -> u32 {
    target
        .minimum_version
        .as_deref()
        .and_then(|version| version.parse().ok())
        .or_else(|| target.id.rsplit('-').next()?.parse().ok())
        .unwrap_or(1)
}

/// Package the emitted classes into an installable, signed APK.
///
/// **Six tools in a row, and the ordering is not a preference.** `aapt2` writes
/// the container and the binary manifest; `d8` turns class files into the one
/// bytecode ART loads; the dex is added to the container afterwards because
/// `aapt2` has no way to take one; `zipalign` must run before signing, because
/// aligning rewrites offsets and would invalidate a signature; and `apksigner`
/// must be last for the same reason.
///
/// **It is signed with a debug key, and the output says so.** An unsigned APK
/// cannot be installed, so refusing to sign would make the product unbuildable
/// for the thing an APK is for. A release key is a secret and there is no
/// config surface naming one, so inventing a field for it here would be a
/// decision made in the wrong place -- what this does instead is name the
/// keystore it used, so nobody ships one believing otherwise.
#[allow(clippy::too_many_arguments)]
fn package_apk(
    name: &str,
    product: &nts_build::config::Product,
    out: &Utf8Path,
    classes: &Utf8Path,
    target: &nts_build::config::Target,
    tsconfig: &Utf8Path,
    sdk: &AndroidSdk,
    config_roots: &[Utf8PathBuf],
    depends: &[Utf8PathBuf],
) -> Result<Utf8PathBuf> {
    let min_api = android_min_api(target);
    let staged = out.join("apk");
    drop(std::fs::remove_dir_all(&staged));
    std::fs::create_dir_all(&staged).with_context(|| format!("creating {staged}"))?;
    let manifest = write_android_manifest(
        name,
        product,
        &staged,
        target,
        tsconfig,
        config_roots,
        min_api,
    )?;

    // **The runtime jar goes in, and this is where it stops being optional.**
    // A jar consumer resolves the runtime as a dependency; an APK has no
    // resolver at install time, so every class the program loads has to be in
    // the dex or the app dies at its first call with a `NoClassDefFoundError`.
    let runtime = out.join(RUNTIME_JAR);
    let mut d8 = sdk.tool("d8");
    d8.arg("--release")
        .arg("--min-api")
        .arg(min_api.to_string())
        .arg("--output")
        .arg(staged.as_str())
        .arg(classes.as_str())
        .arg(runtime.as_str());
    // **And every pinned jar**, for exactly the reason the runtime is not
    // optional one comment above: an APK has no resolver at install time, so a
    // class that is not in the dex is a `NoClassDefFoundError` at the first
    // call rather than a build failure.
    for jar in depends {
        d8.arg(jar.as_str());
    }
    run_tool(d8, "d8", "convert the class files to dex")?;

    let unsigned = staged.join("unsigned.apk");
    let mut aapt2 = sdk.tool("aapt2");
    aapt2
        .arg("link")
        .arg("-o")
        .arg(unsigned.as_str())
        .arg("-I")
        .arg(sdk.platform_jar.as_str())
        .arg("--manifest")
        .arg(manifest.as_str())
        .arg("--min-sdk-version")
        .arg(min_api.to_string())
        .arg("--target-sdk-version")
        .arg(target.id.rsplit('-').next().unwrap_or("36"));
    run_tool(aapt2, "aapt2", "link the APK")?;

    // `jar --update` rather than a zip library, for the same reason
    // `package_jvm` and `package_aar` shell out to `jar`: the JDK is already a
    // hard requirement of this backend, and a second zip implementation in the
    // tree is a second set of answers about compression and alignment.
    let resources = staged.join("resources");
    let jars: Vec<_> = [classes.to_owned(), runtime]
        .into_iter()
        .chain(depends.iter().cloned())
        .collect();
    jar_resources::unpack_resources(&jars, &staged.join("unpacked"), &resources)?;
    // D8 emits classes2.dex and later files when its method limit is reached.
    // Copy the complete output alongside resources before updating the APK.
    let mut dex_count = 0;
    for entry in std::fs::read_dir(&staged)? {
        let entry = entry?;
        let name = entry.file_name();
        let text = name.to_string_lossy();
        if entry.file_type()?.is_file() && text.starts_with("classes") && text.ends_with(".dex") {
            std::fs::copy(entry.path(), resources.join(text.as_ref()))?;
            dex_count += 1;
        }
    }
    if dex_count == 0 {
        bail!("`d8` produced no dex files for product `{name}`");
    }
    let mut add = nts_codegen_jvm::toolchain::command("jar");
    add.arg("--update")
        .arg("--file")
        .arg(unsigned.as_str())
        .arg("-C")
        .arg(resources.as_str())
        .arg(".");
    run_tool(add, "jar", "add dex and dependency resources to the APK")?;

    let aligned = staged.join("aligned.apk");
    let mut zipalign = sdk.tool("zipalign");
    zipalign
        .arg("-p")
        .arg("-f")
        .arg("4")
        .arg(unsigned.as_str())
        .arg(aligned.as_str());
    run_tool(zipalign, "zipalign", "align the APK")?;

    let keystore = debug_keystore(out)?;
    let artifact = out.join(format!("{name}.apk"));
    let mut sign = sdk.tool("apksigner");
    sign.arg("sign")
        .arg("--ks")
        .arg(keystore.as_str())
        .arg("--ks-pass")
        .arg("pass:android")
        .arg("--ks-key-alias")
        .arg("androiddebugkey")
        .arg("--key-pass")
        .arg("pass:android")
        .arg("--out")
        .arg(artifact.as_str())
        .arg(aligned.as_str());
    run_tool(sign, "apksigner", "sign the APK")?;
    Ok(artifact)
}

/// An executable JVM program: the classes, the runtime, and a `Main-Class`.
///
/// **The entry is module evaluation, not an exported `main`.** That is the C
/// lane's rule -- `write_standalone` generates a `main()` that runs the module
/// initialiser, "because that is what an executable is" -- and this is the same
/// fact one mangling away. The launcher delegates to `nts.rt.NtsMain`, which
/// runs module evaluation and then drains timers and promise jobs. Calling the
/// initialiser alone silently drops those callbacks when `java -jar` exits.
/// The JVM examples and test262 cases (`tooling/jvm/launch.ts`) and whole-program tests check `NtsMain`'s reflective `module$init` name in the gate before a jar reaches a user.
///
/// **A program with nothing to evaluate still gets a launcher.** `initializes`
/// is false for a module that only declares things, and the C lane handles that
/// case by generating a `main()` that does nothing rather than by refusing.
///
/// **Shaded rather than declared.** A `jar` product reports two artifacts and
/// lets the consumer choose, because a library meeting another library needs
/// the choice; an executable has no consumer to resolve anything, so `java -jar`
/// has to work and the runtime goes in. That is the same reasoning as
/// `package_apk`'s dex, one container over.
fn package_runnable_jar(
    name: &str,
    out: &Utf8Path,
    classes: &Utf8Path,
    initializes: bool,
    depends: &[Utf8PathBuf],
) -> Result<Utf8PathBuf> {
    let staged = out.join("jar");
    drop(std::fs::remove_dir_all(&staged));
    std::fs::create_dir_all(&staged).with_context(|| format!("creating {staged}"))?;

    let call = if initializes {
        format!(
            "nts.rt.NtsMain.main(new String[] {{\"{}\"}});",
            nts_codegen_jvm::PROGRAM.replace('/', ".")
        )
    } else {
        "// the module declares only types and functions: nothing to evaluate".to_owned()
    };
    let launcher = staged.join("NtsMain.java");
    std::fs::write(
        &launcher,
        format!(
            "// Generated by nts. Run module evaluation and drain the event loop.
             public final class NtsMain {{
                 public static void main(String[] args) throws Exception {{
                     {call}
                 }}
             }}
"
        ),
    )
    .with_context(|| format!("writing {launcher}"))?;

    // Against the emitted classes and the runtime, because the launcher names a
    // generated class and `javac` resolves it from the classpath like any other.
    let runtime = out.join(RUNTIME_JAR);
    let built = staged.join("classes");
    std::fs::create_dir_all(&built).with_context(|| format!("creating {built}"))?;
    let mut javac = nts_codegen_jvm::toolchain::command("javac");
    javac
        .arg("--release")
        .arg("8")
        .arg("-nowarn")
        .arg("-classpath")
        .arg(format!("{classes}:{runtime}"))
        .arg("-d")
        .arg(built.as_str())
        .arg(launcher.as_str());
    run_tool(javac, "javac", "compile the launcher")?;

    // One jar, assembled by unpacking the two it is made of. `jar` has no
    // "merge these archives" mode, and a classpath cannot be expressed inside a
    // `java -jar` invocation -- `Class-Path` in the manifest is relative to the
    // jar and would make the artifact depend on a file beside it, which is the
    // thing a single executable artifact exists to avoid.
    //
    // **A pinned dependency is unpacked here for the same reason**, rather than
    // named in `Class-Path`: that decision is made one paragraph up, and a jar
    // that shipped its own classes inside and its dependencies' beside would be
    // two answers to what a single artifact means. Unpacking is last-wins where
    // two jars carry the same class, which is what every shading tool does and
    // is worth knowing rather than discovering.
    //
    // **Every path made absolute first, because this is the one command in the
    // build that changes its working directory.** `--file` is then resolved
    // against `built` rather than against ours, so `nts build` with no argument
    // -- where the output directory is the relative `.nts/build/...` -- died on
    // `tool.jar (No such file or directory)` while the same build with an
    // absolute project path succeeded. Every test of this path passed an
    // absolute path, so nothing was looking: `CARGO_TARGET_TMPDIR` is absolute,
    // which is the same blind spot `absolute()` above was written for.
    let unpacked: Vec<Utf8PathBuf> = [classes, runtime.as_path()]
        .into_iter()
        .map(absolute)
        .chain(depends.iter().map(|jar| absolute(jar)))
        .collect();
    for source in &unpacked {
        let mut unpack = nts_codegen_jvm::toolchain::command("jar");
        unpack
            .arg("--extract")
            .arg("--file")
            .arg(source.as_str())
            .current_dir(built.as_str());
        run_tool(unpack, "jar", "unpack a jar into the executable")?;
    }
    // A signature in the runtime jar's manifest would be checked against
    // contents that are now different; there is none today, and removing the
    // manifests we did not write costs nothing and keeps it that way.
    jar_resources::remove_signatures(&built.join("META-INF"))?;

    // **Built beside and then moved over.** `package_jvm` already wrote
    // `<name>.jar` -- the classes this is assembled *from* -- so creating the
    // executable at that path would have `jar` writing its own input. The
    // unpack above happens first and it would work today, which is exactly the
    // kind of ordering that survives until somebody reorders two lines.
    let artifact = out.join(format!("{name}.jar"));
    nts_publication::publish(artifact.as_std_path(), |assembled| {
        let mut package = create_jar();
        package
            .arg("--file")
            .arg(assembled)
            .arg("--main-class")
            .arg("NtsMain")
            .arg("-C")
            .arg(built.as_str())
            .arg(".");
        run_tool(package, "jar", "package the executable jar").map_err(std::io::Error::other)
    })
    .with_context(|| format!("publishing the executable jar to {artifact}"))?;
    Ok(artifact)
}

/// The one `AndroidManifest.xml` an APK carries, and what it refuses to guess.
#[allow(clippy::too_many_arguments)]
fn write_android_manifest(
    name: &str,
    product: &nts_build::config::Product,
    staged: &Utf8Path,
    target: &nts_build::config::Target,
    tsconfig: &Utf8Path,
    config_roots: &[Utf8PathBuf],
    min_api: u32,
) -> Result<Utf8PathBuf> {
    // **An APK is the last artifact, so there is no consumer left to merge.**
    // `build/src/config.rs` says a fragment is "read, not merged" because an
    // AAR carries it and the consumer's Gradle merges it -- and here we *are*
    // that build. So either this merges them or it refuses, and a partial
    // merger would ship the half it got wrong inside an artifact nobody
    // re-reads. `biometrics` is the case: its fragment declares
    // `USE_BIOMETRIC`, and its own comment says omitting it means "a consumer
    // sees a crash and not a denial".
    let contributed = contributed_manifest_fragments(config_roots, target, tsconfig);
    let own = android_manifest_fragments(target, tsconfig);
    let manifest = staged.join("AndroidManifest.xml");
    match own.as_slice() {
        // **Refused only where it would otherwise be silent.** An app that
        // declares its own fragment owns its manifest, and whether it covers
        // what its packages need is the author's call -- visible in a file they
        // wrote. An app that declares none gets a generated manifest, and
        // generating one while a package needed a permission is the case that
        // ships an APK which installs and then crashes: `biometrics`' fragment
        // says so itself, "a consumer that omits it sees a crash and not a
        // denial".
        [] if !contributed.is_empty() => bail!(
            "product `{name}` targets {} and {} package(s) contribute a manifest \
             fragment: {}. This would otherwise generate a manifest that silently \
             carries none of them, and merging them is AGP's manifest merger, which \
             this does not reimplement. Declare an `AndroidManifest.xml` for the app \
             stating what they need, where the person shipping it can see it",
            target.id,
            contributed.len(),
            contributed.join(", ")
        ),
        [] => {
            let id = product.application_id.as_deref().with_context(|| {
                format!(
                    "product `{name}` is an APK and declares no `id`. An APK's manifest \
                     must name a package and this cannot invent one: two apps sharing an \
                     id cannot be installed side by side. Add `id: \"com.example.{name}\"` \
                     to the product, or declare a manifest fragment of your own"
                )
            })?;
            std::fs::write(
                &manifest,
                format!(
                    "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
                     <!-- Generated by nts from the product's `id`, `minSdk` and target. \
                     Declare a manifest fragment to own this file. -->\n\
                     <manifest xmlns:android=\"http://schemas.android.com/apk/res/android\"\n\
                     \x20         package=\"{id}\">\n\
                     \x20 <uses-sdk android:minSdkVersion=\"{min_api}\" />\n\
                     \x20 <application android:label=\"{name}\" />\n\
                     </manifest>\n"
                ),
            )
            .with_context(|| format!("writing {manifest}"))?;
        }
        [one] => {
            let project = tsconfig.parent().unwrap_or_else(|| Utf8Path::new("."));
            std::fs::copy(project.join(&one.path), &manifest)
                .with_context(|| format!("copying {} into the APK", one.path))?;
        }
        // **Refused rather than merged.** AGP's manifest merger is a
        // specification -- node ordering, `tools:` markers, attribute conflict
        // rules -- and `build/src/config.rs` already says a fragment is carried
        // and merged by the consumer's build. A partial merger here would be a
        // second answer to that, and the half it got wrong would ship silently
        // in an artifact nobody re-reads.
        several => bail!(
            "product `{name}` has {} manifest fragments covering {}. An APK carries one \
             `AndroidManifest.xml` and merging them is AGP's manifest merger, which this \
             does not reimplement. Declare one fragment for the application that states \
             what the others would have contributed",
            several.len(),
            target.id
        ),
    }
    Ok(manifest)
}

/// Manifest fragments contributed by packages *other than* the project itself.
///
/// **A different question from `android_manifest_fragments`, not a second
/// answer to it.** That one asks which fragment this project declares, and an
/// AAR's answer is its own: a library ships its fragment for the consumer's
/// build to merge, which is what `build/src/config.rs` means by "read, not
/// merged". An APK has no consumer downstream, so it has to ask the other
/// question -- what did everything I depend on need -- and the two lists are
/// genuinely different rather than the same list read twice.
fn contributed_manifest_fragments(
    config_roots: &[Utf8PathBuf],
    target: &nts_build::config::Target,
    tsconfig: &Utf8Path,
) -> Vec<String> {
    let own = nts_build::config::beside(tsconfig);
    let mut found = Vec::new();
    for config_path in config_roots {
        if own.as_ref() == Some(config_path) {
            continue;
        }
        let package = config_path.parent().unwrap_or_else(|| Utf8Path::new("."));
        let Ok(resolved) = nts_build::config::resolve(config_path) else {
            continue;
        };
        for entry in &resolved.manifests {
            if entry.covers(&target.id, target.minimum_version.as_deref()) {
                found.push(package.join(&entry.path).to_string());
            }
        }
    }
    found.sort();
    found
}

/// Every dependency claim covering this target, from the app and its packages.
///
/// **The app's own config counts too**, unlike the manifest walk above: a
/// fragment an app declares is placed by the packaging step that knows where
/// the app's own manifest goes, whereas a dependency is a dependency wherever
/// it was declared. An app linking `libnotify` directly and an app getting it
/// through a package need the same flag on the same link line.
///
/// Ordered by config path so a link line does not reorder between runs for a
/// reason nobody changed.
fn dependencies_for(
    config_roots: &[Utf8PathBuf],
    target: &nts_build::config::Target,
) -> Result<nts_build::dependencies::Resolution> {
    let mut roots: Vec<&Utf8PathBuf> = config_roots.iter().collect();
    roots.sort();
    let mut total = nts_build::dependencies::Resolution::default();
    for config_path in roots {
        let directory = config_path.parent().unwrap_or_else(|| Utf8Path::new("."));
        // A config that does not parse is not this function's error to report:
        // everything else reading these roots skips one too, and the build
        // fails on it where it is actually used.
        let Ok(resolved) = nts_build::config::resolve(config_path) else {
            continue;
        };
        if resolved.dependencies.is_empty() {
            continue;
        }
        let one = nts_build::dependencies::resolve(
            directory,
            &resolved.dependencies,
            &target.id,
            target.minimum_version.as_deref(),
        )
        .with_context(|| format!("resolving the dependencies `{config_path}` declares"))?;
        total.absorb(one);
    }
    Ok(total)
}

/// The manifest fragments a target's packages contribute.
///
/// Shared by the AAR and APK paths because it is one question -- which
/// fragments are for this target -- and two readings of it would be two answers
/// the first time `covers` changes.
fn android_manifest_fragments(
    target: &nts_build::config::Target,
    tsconfig: &Utf8Path,
) -> Vec<nts_build::config::Manifest> {
    let declared = nts_build::config::beside(tsconfig)
        .and_then(|path| nts_build::config::resolve(&path).ok())
        .map(|resolved| resolved.manifests)
        .unwrap_or_default();
    declared
        .into_iter()
        .filter(|entry| entry.covers(&target.id, target.minimum_version.as_deref()))
        .collect()
}

/// The debug key an APK is signed with, generated once and kept.
///
/// **Generated rather than required.** An absent keystore is the ordinary state
/// of a machine that has never built an Android app, and "absent is not an
/// error" -- Gradle makes the same one for the same reason. It is kept beside
/// the artifact rather than in `~/.android` so that deleting a build directory
/// deletes it: a key under `$HOME` outlives every project that used it, and a
/// *debug* key that outlives its project is one somebody eventually ships.
fn debug_keystore(out: &Utf8Path) -> Result<Utf8PathBuf> {
    let keystore = out.join("debug.keystore");
    if keystore.is_file() {
        return Ok(keystore);
    }
    let mut keytool = nts_codegen_jvm::toolchain::command("keytool");
    keytool
        .arg("-genkeypair")
        .arg("-keystore")
        .arg(keystore.as_str())
        .arg("-storepass")
        .arg("android")
        .arg("-keypass")
        .arg("android")
        .arg("-alias")
        .arg("androiddebugkey")
        .arg("-keyalg")
        .arg("RSA")
        .arg("-keysize")
        .arg("2048")
        .arg("-validity")
        .arg("10950")
        .arg("-dname")
        .arg("CN=Android Debug, O=Android, C=US");
    run_tool(keytool, "keytool", "generate a debug signing key")?;
    Ok(keystore)
}

/// Where `node_api.h` is, for a product that is a Node addon.
///
/// **Searched, then refused by name.** A `.node` is a shared object that node
/// dlopens, and its one link-time dependency is that header -- there is no
/// library to link against, because the symbols resolve out of the host process
/// at load. So the only way this fails is the header being absent, and the fix
/// is one of two things a message can name.
///
/// Upward from the project, because `node-api-headers` is an ordinary
/// dependency of a project that builds an addon and lands in a `node_modules`
/// at or above it.
fn napi_include(project: &Utf8Path) -> Option<Utf8PathBuf> {
    if let Ok(named) = std::env::var("NTS_NAPI_INCLUDE") {
        return Some(Utf8PathBuf::from(named));
    }
    // **The pinned clone before the npm package**, which is the order
    // `tooling/conformance/build.sh` already chose and states the reason for:
    //
    // > `third_party/node/src` first, because it is the only candidate that is
    // > *pinned*: the clone is at the tag in `.tool-versions`, so `node_api.h`
    // > there and `deps/uv/include/uv.h` beside it are the same commit as the
    // > `lib` being ported. `node-api-headers` does not carry `uv.h` at all,
    // > which is how the system one used to get in -- and libuv is not
    // > ABI-stable, so a version match by luck is what that was.
    //
    // This function was a second, narrower answer to that question: it knew
    // only about `node_modules/node-api-headers` and the system directory, so
    // in a checkout that vendors the headers it reported *none* and every
    // `node-addon` product in this tree refused to build. Two derivations of
    // one fact, and the narrower one was the guard.
    //
    // Each candidate is looked for at every ancestor, because the project may
    // be an example several directories inside the checkout.
    for relative in [
        "third_party/node/src",
        "node_modules/node-api-headers/include",
    ] {
        let mut at = Some(project);
        while let Some(directory) = at {
            let candidate = directory.join(relative);
            if candidate.join("node_api.h").exists() {
                return Some(candidate);
            }
            at = directory.parent();
        }
    }
    let system = Utf8PathBuf::from("/usr/include/node");
    system.join("node_api.h").exists().then_some(system)
}

/// The translation unit that runs module evaluation when a library loads.
const PROGRAM_SOURCE_NAME: &str = "program.c";
/// The program as the LLVM backend renders it, compiled in `program.c`'s place.
const PROGRAM_IR_NAME: &str = "program.ll";

/// The host this build is running on, as the config spells an `os`.
fn host_os() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "linux"
    }
}

fn host_arch() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else {
        "x86_64"
    }
}

/// Whether a target is the machine we are standing on.
fn is_host(target: &nts_build::config::Target) -> bool {
    target.os == host_os()
        && target.arch.as_deref().unwrap_or(host_arch()) == host_arch()
        && match target.id.as_str() {
            "linux-musl" => cfg!(target_env = "musl"),
            "linux-gnu" => !cfg!(target_env = "musl"),
            _ => true,
        }
}

/// The LLVM triple `zig cc -target` takes for a target.
fn zig_triple(target: &nts_build::config::Target) -> Option<String> {
    let arch = target.arch.as_deref().unwrap_or(host_arch());
    // One vocabulary, because the config has one: `Os` is
    // `linux | macos | windows | ios | android | jvm`. `target.node` used to
    // take a free string and a fixture spelled its machines npm's way, so
    // `win32` reached here and matched nothing -- reported as "no cross
    // compiler configured for that pair" about an ordinary pair.
    let rest = match target.os.as_str() {
        "linux" if target.id == "linux-musl" => "linux-musl",
        "linux" => "linux-gnu",
        "windows" => "windows-gnu",
        _ => return None,
    };
    Some(format!("{arch}-{rest}"))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CompilerFamily {
    Clang,
    Gcc,
}

/// The C compiler for a target, and the refusal where there is none.
///
/// **Measured before it was written, because the goal said to.** `zig cc` is a
/// drop-in for `clang` on the host -- `tests/programs/library` builds the same
/// artifact through either -- and it cross-compiles *this compiler's generated
/// C*, which is the question that matters and is not the same as whether zig
/// cross-compiles. Run against `program.c` and `nts_runtime.c`:
///
///     x86_64-windows-gnu    PE32+ executable for MS Windows (DLL)
///     x86_64-linux-musl     ELF 64-bit LSB shared object
///     aarch64-linux-gnu     ELF 64-bit LSB shared object, ARM aarch64
///     aarch64-macos-none    FAILED: unknown type name `malloc_zone_t`
///
/// **That last line was read as "Apple needs its SDK", and it did not.** zig
/// bundles the Darwin headers; the runtime's own `_POSIX_C_SOURCE` made
/// Darwin's `malloc/malloc.h` hide the typedef it then uses, and a real SDK
/// fails identically. `_DARWIN_C_SOURCE` in the runtime fixed it (measured
/// 2026-09-23: the same cross build, one binary before the define and one
/// after, stops at `malloc.h:108` and reaches the linker respectively). macOS
/// now has its own branch, `apple_toolchain`, and iOS stays refused by name.
///
/// **An explicit `CC` wins, including for a cross target.** Somebody who sets
/// `CC=x86_64-w64-mingw32-gcc` has chosen; second-guessing them would be this
/// deciding something the environment already decided.
/// A compiler, resolved once and spawnable many times.
///
/// `std::process::Command` is not `Clone` and the probe for `zig` is a process
/// spawn, so resolving per object file would fork once per translation unit to
/// re-answer a question that cannot change during a build.
#[derive(Clone)]
struct Toolchain {
    family: std::cell::OnceCell<CompilerFamily>,
    program: String,
    leading: Vec<String>,
    /// Flags only a link takes. Kept out of `leading` because every compile
    /// here that is not a link -- the witness above all, at `-Werror` -- turns
    /// an unused `-fuse-ld=` or `-L` into an error.
    link: Vec<String>,
    /// The command line that links, where it is not `program`: the driver that
    /// carries the target's C runtime. Windows compiles with clang, which reads
    /// headers faithfully, and links with `zig cc`, which alone carries mingw's
    /// CRT and import libraries (`windows_toolchain`).
    linker: Option<Vec<String>>,
    /// Whether compiles and the link take [`compile_flags::LTO`]: the host's
    /// clang. A `CC` that is not clang (gcc spells it differently) and the
    /// cross toolchains, until each is shown to link bitcode, do not.
    ///
    /// [`compile_flags::LTO`]: nts_codegen_common::compile_flags::LTO
    lto: bool,
    /// The CPU flags its compiles take ([`cpu_flags`]). Empty for the cross
    /// toolchains until each is checked, as [`Toolchain::lto`] is.
    cpu: Vec<String>,
    /// What its LTO link adds besides [`lto_flags`]: the same tuning where
    /// the link generates the code ([`cpu_flags_at_link`]).
    cpu_at_link: Vec<String>,
}

impl Toolchain {
    fn compiler_family_probe(command: &mut std::process::Command) -> Result<std::process::Output> {
        let parent = std::path::absolute(std::env::temp_dir())?;
        // A named input keeps Clang's synthetic stdin path out of the caller's
        // directory. The tool, wrappers and flags still resolve from that directory.
        nts_publication::scratch(&parent, |scratch| {
            let input = scratch.join("compiler-family.c");
            std::fs::write(&input, [])?;
            command
                .args(["-dM", "-E", "-x", "c"])
                .arg(&input)
                .stdin(std::process::Stdio::null())
                .output()
        })
        .map_err(Into::into)
    }

    /// Identify the actual command once, including wrappers and target args.
    /// LLVM preflight and the PIC policy consume the same answer.
    fn compiler_family(&self) -> Result<CompilerFamily> {
        if let Some(family) = self.family.get() {
            return Ok(*family);
        }
        // Ask the actual command, including wrappers and target arguments.
        // Its filename (cc, ccache, etc.) cannot identify the compiler.
        let output = Self::compiler_family_probe(&mut self.command()).with_context(|| {
            format!(
                "detecting C compiler interposition policy for {}",
                self.key()
            )
        })?;
        ensure!(
            output.status.success(),
            "detecting C compiler interposition policy for {} failed:\n{}",
            self.key(),
            String::from_utf8_lossy(&output.stderr)
        );
        let macros = std::str::from_utf8(&output.stdout)
            .context("detecting C compiler interposition policy: non-UTF-8 predefined macros")?;
        let family = if macros
            .lines()
            .any(|line| line.starts_with("#define __clang__ "))
        {
            CompilerFamily::Clang
        } else {
            ensure!(
                macros
                    .lines()
                    .any(|line| line.starts_with("#define __GNUC__ ")),
                "detecting C compiler interposition policy for {}: expected GCC or clang predefined macros",
                self.key()
            );
            CompilerFamily::Gcc
        };
        let _ = self.family.set(family);
        Ok(family)
    }

    /// The link owns visibility; foreign sources keep their own semantics.
    /// GCC's PIC default prevents mandatory runtime inlining.
    fn owned_pic_flags(&self, pic: bool) -> Result<Vec<String>> {
        if pic && self.compiler_family()? == CompilerFamily::Gcc {
            Ok(vec!["-fno-semantic-interposition".to_owned()])
        } else {
            Ok(Vec::new())
        }
    }

    /// The SDK and target triple of an Apple toolchain, from its leading
    /// `-target` and `-isysroot`: what Swift compiles for.
    fn apple_target(&self) -> Option<(String, String)> {
        let after = |flag: &str| {
            self.leading
                .windows(2)
                .find(|pair| pair[0] == flag)
                .map(|pair| pair[1].clone())
        };
        let triple = after("-target").filter(|triple| triple.contains("-apple-"))?;
        Some((after("-isysroot")?, triple))
    }

    fn command(&self) -> std::process::Command {
        let mut command = std::process::Command::new(&self.program);
        command.args(&self.leading);
        command
    }

    fn command_in(&self, directory: &Utf8Path) -> Result<std::process::Command> {
        let mut command = std::process::Command::new(native_paths::program(&self.program)?);
        command
            .args(native_paths::arguments(&self.leading, directory)?)
            .current_dir(directory);
        Ok(command)
    }

    /// `command`, for a link.
    fn link_command(&self, directory: &Utf8Path, shared: bool) -> Result<std::process::Command> {
        let mut command = match self.linker.as_deref() {
            Some([program, leading @ ..]) => {
                let mut command = std::process::Command::new(native_paths::program(program)?);
                command
                    .args(native_paths::arguments(leading, directory)?)
                    .current_dir(directory);
                command
            }
            _ => self.command_in(directory)?,
        };
        // An automatic static-executable default cannot turn a requested
        // shared library into a static link. Explicit driver argv stays intact.
        let link: Vec<_> = self
            .link
            .iter()
            .filter(|flag| !shared || flag.as_str() != "-static")
            .cloned()
            .collect();
        command.args(native_paths::arguments(&link, directory)?);
        Ok(command)
    }

    /// What the object cache keys on, so a target change is a cache miss.
    fn key(&self) -> String {
        format!("{} {}", self.program, self.leading.join(" "))
    }
}

#[cfg(all(test, unix))]
#[test]
fn compiler_family_probe_keeps_relative_wrapper_inputs() -> Result<()> {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::process::Command;

    let caller = crate::scratch::StdScratchDir::in_std_target("compiler-family-relative-inputs");
    fs::create_dir(caller.join("include"))?;
    fs::create_dir(caller.join("sysroot"))?;
    fs::write(
        caller.join("include/probe.h"),
        "#define NTS_PROBE_INCLUDE 1\n",
    )?;
    fs::write(caller.join("sysroot/marker"), [])?;
    symlink("include/probe.h", caller.join("<stdin>"))?;
    crate::scratch::write_executable(
        caller.join("cc"),
        r#"#!/bin/sh
set -eu
test "$1" = --sysroot=sysroot
test -f sysroot/marker
for input do :; done
test -f "$input"
printf '%s\n' "$input" > probe-path
if test -f fail; then exit 23; fi
exec clang "$@"
"#,
    )?;

    for status in [0, 23] {
        if status != 0 {
            fs::write(caller.join("fail"), [])?;
        }
        let output = Toolchain::compiler_family_probe(
            Command::new("./cc").current_dir(caller.as_path()).args([
                "--sysroot=sysroot",
                "-I",
                "include",
                "-include",
                "probe.h",
            ]),
        )?;
        assert_eq!(
            output.status.code(),
            Some(status),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        if status == 0 {
            let macros = String::from_utf8_lossy(&output.stdout);
            assert!(macros.contains("#define __clang__ "));
            assert!(macros.contains("#define NTS_PROBE_INCLUDE 1"));
        }
        let observed = fs::read_to_string(caller.join("probe-path"))?;
        let input = std::path::Path::new(observed.trim());
        let directory = input.parent().context("named input has no parent")?;
        assert!(input.is_absolute());
        assert!(!directory.exists());
    }
    Ok(())
}

/// Raises its flag when dropped: on return, and on a panic, which a thread
/// scope would otherwise wait out forever while its spawners loop. The gate's
/// supervision of the test process is the outer bound.
#[cfg(all(test, unix))]
struct StopOnDrop<'flag>(&'flag std::sync::atomic::AtomicBool);

#[cfg(all(test, unix))]
impl Drop for StopOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// How many of `runs` fresh executables, each written by `write` and then run
/// at once, fail with `ETXTBSY` while `spawners` threads keep spawning
/// children. A child holds a copy of every descriptor open in this process
/// until its `exec`, so an executable written with an in-process descriptor
/// can be busy when it is run. With `spawners` at zero the same loop is the
/// control: nothing else forks, so any writer passes.
#[cfg(all(test, unix))]
fn busy_executables(
    write: fn(&std::path::Path, &[u8]) -> std::io::Result<()>,
    spawners: usize,
    runs: usize,
) -> Result<usize> {
    use std::sync::atomic::{AtomicBool, Ordering};

    let directory = crate::scratch::StdScratchDir::in_std_target("busy-executables");
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let guard = StopOnDrop(&stop);
        let spawning: Vec<_> = (0..spawners)
            .map(|_| {
                scope.spawn(|| -> std::io::Result<()> {
                    while !stop.load(Ordering::Relaxed) {
                        std::process::Command::new("true").status()?;
                    }
                    Ok(())
                })
            })
            .collect();
        let busy = (0..runs).try_fold(0, |busy, run| -> Result<usize> {
            let path = directory.join(format!("run-{run}"));
            write(&path, b"#!/bin/sh\nexit 7\n")?;
            match std::process::Command::new(&path).status() {
                Err(error) if error.raw_os_error() == Some(26) => Ok(busy + 1),
                Err(error) => Err(error.into()),
                Ok(status) => {
                    ensure!(
                        status.code() == Some(7),
                        "{} ran as {status}",
                        path.display()
                    );
                    Ok(busy)
                }
            }
        });
        drop(guard);
        for spawner in spawning {
            spawner
                .join()
                .map_err(|_| anyhow::anyhow!("a spawning thread panicked"))??;
        }
        busy
    })
}

/// Executables a test writes and runs stay runnable while other threads of
/// the harness spawn children (#1555): `scratch::write_executable` never holds
/// a write descriptor in this process.
#[cfg(all(test, unix))]
#[test]
fn written_executables_are_never_busy_while_threads_spawn() -> Result<()> {
    let busy = busy_executables(
        |path, contents| crate::scratch::write_executable(path, contents),
        8,
        200,
    )?;
    assert_eq!(busy, 0, "runs refused with ETXTBSY");
    Ok(())
}

/// [`compile_flags::LTO`] as owned arguments, for a toolchain that takes them.
///
/// [`compile_flags::LTO`]: nts_codegen_common::compile_flags::LTO
fn lto_flags() -> impl Iterator<Item = String> {
    nts_codegen_common::compile_flags::LTO
        .iter()
        .map(|flag| (*flag).to_owned())
}

fn is_x86_64(target: &nts_build::config::Target) -> bool {
    target
        .arch
        .as_deref()
        .map_or(std::env::consts::ARCH == "x86_64", |arch| arch == "x86_64")
}

fn owned_flags(flags: &[&str]) -> impl Iterator<Item = String> {
    flags.iter().map(|flag| (*flag).to_owned())
}

/// The CPU flags for `target`, and nothing on another architecture. On x86-64:
/// its loop alignment ([`compile_flags::X86_64_LOOPS`]) at every CPU level, and
/// x86-64-v3 ([`compile_flags::X86_64_V3`]) unless it says `cpu: "baseline"`.
///
/// [`compile_flags::X86_64_LOOPS`]: nts_codegen_common::compile_flags::X86_64_LOOPS
/// [`compile_flags::X86_64_V3`]: nts_codegen_common::compile_flags::X86_64_V3
fn cpu_flags(target: &nts_build::config::Target) -> Result<Vec<String>> {
    let x86_64 = is_x86_64(target);
    let loops = owned_flags(if x86_64 {
        nts_codegen_common::compile_flags::X86_64_LOOPS
    } else {
        &[]
    });
    match target.cpu.as_deref() {
        None if x86_64 => Ok(loops
            .chain(owned_flags(nts_codegen_common::compile_flags::X86_64_V3))
            .collect()),
        None | Some("baseline") => Ok(loops.collect()),
        Some(other) => bail!(
            "target `{}` names cpu `{other}`; the one value is \"baseline\", which builds for every \
             x86-64 CPU instead of x86-64-v3",
            target.id
        ),
    }
}

/// What an LTO link for `target` adds to generate code as [`cpu_flags`]
/// compiles it: [`compile_flags::X86_64_LOOPS_AT_LINK`] on x86-64.
///
/// [`compile_flags::X86_64_LOOPS_AT_LINK`]: nts_codegen_common::compile_flags::X86_64_LOOPS_AT_LINK
fn cpu_flags_at_link(target: &nts_build::config::Target) -> Vec<String> {
    if is_x86_64(target) {
        owned_flags(nts_codegen_common::compile_flags::X86_64_LOOPS_AT_LINK).collect()
    } else {
        Vec::new()
    }
}

fn toolchain_for(name: &str, target: &nts_build::config::Target) -> Result<Toolchain> {
    let tools = if is_host(target) || std::env::var_os("CC").is_some() {
        // `CC` split on whitespace, for the reason `bind.rs` states: it is a
        // command line and not a program name, so `zig cc`, `ccache clang` and
        // `xcrun clang` are all unusable when it is read as a file to execute.
        let spec = std::env::var("CC").unwrap_or_else(|_| "clang".to_owned());
        let mut words = spec.split_whitespace();
        let program = words.next().unwrap_or("clang").to_owned();
        let lto = Utf8Path::new(&program)
            .file_name()
            .is_some_and(|name| name.starts_with("clang"));
        Toolchain {
            family: std::cell::OnceCell::new(),
            program,
            leading: words.map(str::to_owned).collect(),
            link: Vec::new(),
            linker: None,
            lto,
            cpu: cpu_flags(target)?,
            cpu_at_link: cpu_flags_at_link(target),
        }
    } else if target.os == "macos" {
        apple_toolchain(name, target)?
    } else if target.os == "windows" {
        windows_toolchain(name, target)?
    } else if target.os == "ios" {
        ios_toolchain(name, target)?
    } else if target.os == "linux" {
        linux_toolchain(name, target)?
    } else {
        let Some(triple) = zig_triple(target) else {
            bail!(
                "product `{name}` targets {} and this is a {} machine, and there is no \
             cross compiler configured for that pair. Set CC to one",
                target.id,
                host_os()
            )
        };
        if std::process::Command::new("zig")
            .arg("version")
            .output()
            .is_err()
        {
            bail!(
                "product `{name}` targets {} and this is a {} machine, so it has to be \
             cross-compiled. `zig` is what this uses and it is not on PATH -- install \
             it, or set CC to a cross compiler for {triple}",
                target.id,
                host_os()
            )
        }
        Toolchain {
            family: std::cell::OnceCell::new(),
            program: "zig".to_owned(),
            leading: vec!["cc".to_owned(), "-target".to_owned(), triple],
            link: Vec::new(),
            linker: None,
            lto: false,
            cpu: Vec::new(),
            cpu_at_link: Vec::new(),
        }
    };
    if target.backend == "llvm" {
        ensure!(
            tools.compiler_family().with_context(|| format!(
                "identifying compiler for product `{name}` with backend `llvm`"
            ))? == CompilerFamily::Clang,
            "product `{name}` uses backend `llvm`, but compiler command `{}` cannot compile LLVM IR; \
             supported drivers: clang and zig cc (including wrappers). Set CC to one of these, \
             or use backend `c` with GCC",
            tools.key()
        );
    }
    Ok(tools)
}

/// Clang checks and compiles against Zig's target libc headers; Zig supplies
/// that same libc's CRT and linker. Keep the native dependency plan in this
/// toolchain too, so neither a shell wrapper nor a lane libuv build is needed.
fn linux_toolchain(name: &str, target: &nts_build::config::Target) -> Result<Toolchain> {
    let arch = target.arch.as_deref().unwrap_or(host_arch());
    let triple = zig_triple(target).context("Linux target triple")?;
    let zig = zig_lib_dir().with_context(|| {
        format!("product `{name}` needs Zig's libc for {triple}, but zig env did not answer")
    })?;
    let libc = if target.id == "linux-musl" {
        "musl"
    } else {
        "gnu"
    };
    let generic = if libc == "musl" {
        "generic-musl"
    } else {
        "generic-glibc"
    };
    let headers = zig.join("libc/include");
    let mut leading = vec![format!("--target={triple}"), "-nostdlibinc".to_owned()];
    for directory in [
        format!("{arch}-linux-{libc}"),
        generic.to_owned(),
        format!("{arch}-linux-any"),
        "any-linux-any".to_owned(),
    ] {
        leading.extend(["-isystem".to_owned(), headers.join(directory).to_string()]);
    }
    Ok(Toolchain {
        family: std::cell::OnceCell::new(),
        program: "clang".to_owned(),
        leading,
        link: if libc == "musl" {
            vec!["-static".to_owned()]
        } else {
            Vec::new()
        },
        linker: Some(vec![
            "zig".to_owned(),
            "cc".to_owned(),
            "-target".to_owned(),
            triple,
        ]),
        lto: false,
        cpu: Vec::new(),
        cpu_at_link: Vec::new(),
    })
}

/// Where the Apple lane keeps what a macOS build needs and this box does not
/// ship: a sysroot. `tooling/apple/*.sh` fills it.
fn apple_root() -> Utf8PathBuf {
    if let Ok(root) = std::env::var("NTS_APPLE_ROOT") {
        return Utf8PathBuf::from(root);
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_owned());
    Utf8PathBuf::from(home).join(".cache/nts/apple")
}

/// macOS from a machine that is not a Mac: clang, the triple, a sysroot, and
/// `ld64.lld`.
///
/// **clang rather than `zig cc`**, though zig links a Mach-O: every build
/// compiles a witness with `-fsyntax-only`, and `zig cc` does not honour it.
///
/// **One command line for both sysroots.** `NTS_APPLE_SDK` is a real SDK --
/// frameworks, libobjc -- copied off a Mac (`tooling/apple/sync-sdk.sh`).
/// Without one, `<root>/zig-sdk` is zig's bundled Darwin libc arranged as a
/// sysroot (`tooling/apple/zig-sdk.sh`), which reaches every program that
/// needs nothing beyond libSystem. The SDK only changes `-isysroot`.
///
/// The selected Node recipe supplies libuv independently of the SDK.
fn apple_toolchain(name: &str, target: &nts_build::config::Target) -> Result<Toolchain> {
    let arch = target.arch.as_deref().unwrap_or(host_arch());
    // Apple and LLVM spell it `arm64`; the config spells it as Linux does.
    let apple_arch = if arch == "aarch64" { "arm64" } else { arch };
    let minimum = target.minimum_version.as_deref().unwrap_or("11.0");
    let root = apple_root();
    let (sdk, from) = match std::env::var("NTS_APPLE_SDK") {
        Ok(sdk) => (Utf8PathBuf::from(sdk), "NTS_APPLE_SDK"),
        Err(_) => (root.join("zig-sdk"), "the zig-derived sysroot"),
    };
    if !sdk.join("usr/include").is_dir() {
        bail!(
            "product `{name}` targets {} and this is a {} machine, so it is \
             cross-compiled against a macOS sysroot -- and {from} at {sdk} has no \
             `usr/include`. Run `tooling/apple/zig-sdk.sh` for one that covers \
             libSystem-only programs, or set NTS_APPLE_SDK to a MacOSX.sdk",
            target.id,
            host_os()
        )
    }
    let leading = vec![
        "-target".to_owned(),
        format!("{apple_arch}-apple-macos{minimum}"),
        "-isysroot".to_owned(),
        sdk.to_string(),
    ];
    let link = vec!["-fuse-ld=lld".to_owned()];
    Ok(Toolchain {
        family: std::cell::OnceCell::new(),
        program: "clang".to_owned(),
        leading,
        link,
        linker: None,
        lto: false,
        cpu: Vec::new(),
        cpu_at_link: Vec::new(),
    })
}

/// The iOS simulator on an Intel Mac, which is what `x86_64` iOS can only be:
/// the macOS toolchain's command line with the simulator's triple and SDK
/// (`tooling/apple/sync-sdk.sh iphonesimulator`). Its libuv comes from the
/// selected Node recipe. An `aarch64` iOS
/// target is a device, or Apple silicon's simulator, and a device's binary
/// has to be signed, which nothing here does.
fn ios_toolchain(name: &str, target: &nts_build::config::Target) -> Result<Toolchain> {
    let arch = target.arch.as_deref().unwrap_or("aarch64");
    if arch != "x86_64" {
        bail!(
            "product `{name}` targets {} on {arch}, which is an iOS device, and a \
             device's binary has to be signed, which this build does not do. `arch: \
             \"x86_64\"` builds for the iOS simulator on an Intel Mac",
            target.id
        );
    }
    let minimum = target.minimum_version.as_deref().unwrap_or("13.0");
    let root = apple_root();
    let sdk = std::env::var("NTS_IOS_SIMULATOR_SDK")
        .map_or_else(|_| root.join("iPhoneSimulator.sdk"), Utf8PathBuf::from);
    if !sdk.join("usr/include").is_dir() {
        bail!(
            "product `{name}` targets the iOS simulator, and there is no iPhoneSimulator.sdk \
             at {sdk}. Run `tooling/apple/sync-sdk.sh iphonesimulator`, or set NTS_IOS_SIMULATOR_SDK"
        );
    }
    let leading = vec![
        "-target".to_owned(),
        format!("x86_64-apple-ios{minimum}-simulator"),
        "-isysroot".to_owned(),
        sdk.to_string(),
    ];
    let link = vec!["-fuse-ld=lld".to_owned()];
    Ok(Toolchain {
        family: std::cell::OnceCell::new(),
        program: "clang".to_owned(),
        leading,
        link,
        linker: None,
        lto: false,
        cpu: Vec::new(),
        cpu_at_link: Vec::new(),
    })
}

/// The Windows SDK metadata root used by the `WinRT` binder. Native dependency
/// headers and archives come from the embedded Node recipes instead.
fn windows_root() -> Utf8PathBuf {
    if let Ok(root) = std::env::var("NTS_WINDOWS_ROOT") {
        return Utf8PathBuf::from(root);
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_owned());
    Utf8PathBuf::from(home).join(".cache/nts/windows")
}

/// Windows (the mingw-w64 ABI, UCRT) from a machine that is not Windows: clang
/// compiles against zig's bundled mingw headers, and `zig cc` links.
///
/// **Two programs, because each does one half right.**
/// - **The headers go to clang.** Every build compiles a witness with
///   `-fsyntax-only`, and `zig cc` does not honour that flag: it reported
///   `error: FileNotFound` at 1:1 for a file whose `_Static_assert` holds, and
///   the same failure for one whose assertion is false. clang given zig's
///   headers passes the first and rejects the second.
/// - **The link goes to zig.** It alone carries mingw's CRT objects and
///   import libraries. It builds them from source on first use, so there is no
///   sysroot to point clang's own link at.
///
/// **The same configuration zig compiles with**, read from `zig cc -###`: its
/// four mingw include directories, `__MSVCRT_VERSION__=0xE00` (UCRT, which is
/// what zig links), and `_WIN32_WINNT=0x0a00`. With a different CRT macro the
/// headers would select msvcrt.dll's stdio while the link supplies UCRT's.
/// Bitfields need no flag: both default to MS layout for this triple
/// (measured: `struct { char a:4; int b:4; }` is 8 bytes under each).
///
/// The selected Node recipe supplies libuv and its Windows system libraries.
fn windows_toolchain(name: &str, target: &nts_build::config::Target) -> Result<Toolchain> {
    let arch = target.arch.as_deref().unwrap_or(host_arch());
    let Some(zig) = zig_lib_dir() else {
        bail!(
            "product `{name}` targets {} and this is a {} machine, so it is \
             cross-compiled with zig's mingw-w64 -- and `zig env` did not answer. \
             Install zig, or set CC to a cross compiler for {arch}-w64-windows-gnu",
            target.id,
            host_os()
        )
    };
    let leading = windows_compile_flags(arch, &zig);
    let link = Vec::new();
    let linker = vec![
        "zig".to_owned(),
        "cc".to_owned(),
        "-target".to_owned(),
        format!("{arch}-windows-gnu"),
    ];
    Ok(Toolchain {
        family: std::cell::OnceCell::new(),
        program: "clang".to_owned(),
        leading,
        link,
        linker: Some(linker),
        lto: false,
        cpu: Vec::new(),
        cpu_at_link: Vec::new(),
    })
}

/// What a C compile for Windows on `arch` passes clang: the target, zig's four
/// mingw include directories and the macros zig compiles with. One derivation
/// for the build and for `nts bind-winmd`, which reads the same headers.
fn windows_compile_flags(arch: &str, zig: &Utf8Path) -> Vec<String> {
    let mut flags = vec![
        format!("--target={arch}-w64-windows-gnu"),
        "-nostdlibinc".to_owned(),
    ];
    let headers = zig.join("libc/include");
    for directory in [
        format!("{arch}-windows-gnu"),
        "generic-mingw".to_owned(),
        format!("{arch}-windows-any"),
        "any-windows-any".to_owned(),
    ] {
        let directory = headers.join(directory);
        if directory.is_dir() {
            flags.push("-isystem".to_owned());
            flags.push(directory.to_string());
        }
    }
    flags.extend([
        "-D__MSVCRT_VERSION__=0xE00".to_owned(),
        "-D_WIN32_WINNT=0x0a00".to_owned(),
    ]);
    flags
}

/// zig's library directory, which holds the libc headers it bundles, or `None`
/// when there is no `zig` to ask.
fn zig_lib_dir() -> Option<Utf8PathBuf> {
    let output = std::process::Command::new("zig").arg("env").output().ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    // `.lib_dir = "/usr/lib/zig",` since 0.14 (ZON), `"lib_dir": "…"` before
    // (JSON): the value is the next quoted string after the key either way.
    let after = text.split_once("lib_dir")?.1;
    let value = after
        .split('"')
        .nth(if after.starts_with('"') { 2 } else { 1 })?;
    Some(Utf8PathBuf::from(value))
}

fn run(mut command: std::process::Command, what: &str) -> Result<()> {
    let output = command
        .output()
        .with_context(|| format!("running the C compiler for {what}. Set CC to name one"))?;
    if !output.status.success() {
        bail!(
            "{what} failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(())
}

/// Compile and link what `emit_c` wrote into the artifact the product names.
///
/// **The flags are the product's, not a person's.** A shared library needs
/// `-fPIC` and this is not a preference: `nts_env` is thread-local, the default
/// TLS model is local-exec, and linking that into a `.so` fails with
/// `relocation R_X86_64_TPOFF32 ... local-exec is incompatible with -shared`.
/// Twenty-two `build.sh` in this tree each carry their own answer to that.
///
/// The published surface becomes a linker version script rather than
/// `-fvisibility=hidden`, because the emitted headers carry no visibility
/// attributes -- hiding by default would hide the exports too. Without it a
/// two-function library exported 318 symbols, every internal of the runtime and
/// of the vendored dtoa among them, which is the collision
/// `apps/linux-brownfield` describes in a comment and had no field to prevent.
/// Compile the witness, where the program bound something native.
///
/// **Sixteen `build.sh` in this tree do this by hand**, each with its own copy of
/// `-Wall -Wextra -Werror -fsyntax-only`, and it is the check that makes a
/// generated binding a claim rather than an assertion: the witness declares no
/// symbol and defines no function, includes the real headers itself, and fails
/// to compile when what `nts` believes about a struct disagrees with them.
///
/// A build that links a program against a binding it has not checked has skipped
/// the one step that would catch a wrong offset, and a wrong offset is a silently
/// wrong answer rather than a link error.
fn check_witness(
    name: &str,
    out: &Utf8Path,
    native: &[NativeSource],
    tools: &Toolchain,
    cflags: &[String],
) -> Result<()> {
    let witness = out.join(nts_codegen_c::NATIVE_WITNESS_NAME);
    if !witness.exists() {
        return Ok(());
    }
    let mut command = tools.command();
    // `-Wno-deprecated-declarations`: a deprecated declaration is still the
    // declaration, and the witness asks only whether the binding matches it.
    // Under `-Werror` it failed any program that reached one of GIO's
    // deprecated `_finish`es -- `g_drive_eject_finish` -- as a mismatch.
    command
        .args([
            "-std=c11",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-Wno-deprecated-declarations",
            "-fsyntax-only",
        ])
        .arg("-I")
        .arg(out.as_str());
    // **The package's own headers too.** The witness includes what the binding
    // named, and a binding over a package's own header names a file in that
    // package -- `native_witness.c` for `native-copy` includes `point.h`, which
    // is beside `point.c`. Only the generated headers were on the path, so the
    // check failed to compile for a reason that was not what it checks.
    let mut seen: Vec<&Utf8Path> = Vec::new();
    for source in native {
        if !seen.contains(&source.directory.as_path()) {
            command.arg("-I").arg(source.directory.as_str());
            seen.push(source.directory.as_path());
        }
    }
    // **And a dependency's `--cflags`**, which the program and the package's C
    // are compiled with. Without them a header including `<gtk/gtk.h>` failed
    // here as a mismatch, in a build whose every other compile found it.
    command.args(cflags);
    command.arg(witness.as_str());
    let output = command
        .output()
        .with_context(|| format!("compiling the native witness for `{name}`"))?;
    if output.status.success() {
        return Ok(());
    }
    bail!(
        "the binding `{name}` was built against does not match the headers on this \
         machine:\n{}",
        String::from_utf8_lossy(&output.stderr)
    )
}

/// Compile everything this product is made of and link it into one artifact.
///
/// The preflight's resolved toolchain travels with the product so compiler
/// identification is shared with compilation and no driver is resolved twice.
#[allow(clippy::too_many_arguments)]
#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn link_c(
    name: &str,
    product: &nts_build::config::Product,
    out: &Utf8Path,
    wrote: &Wrote,
    native: &[NativeSource],
    cache_dir: Option<&Utf8Path>,
    target: &nts_build::config::Target,
    needs: &nts_build::dependencies::Resolution,
    mut tools: Toolchain,
) -> Result<Utf8PathBuf> {
    // **A static archive is linked by its consumer**, with whatever linker
    // that is, and LTO objects are bitcode: `ld` without clang's plugin reads
    // `libviaC.a` as "file format not recognized". So an archive's objects are
    // native code, and LTO is for what nts links itself.
    if product.kind == "static-library" {
        tools.lto = false;
    }
    let bundled_node = node_dependencies::for_build(target, &tools, wrote, needs)?;
    let mut effective_needs = needs.clone();
    if let Some(artifacts) = &bundled_node {
        let mut includes = artifacts.include_flags.clone();
        includes.extend(effective_needs.cflags);
        effective_needs.cflags = includes;
        effective_needs
            .libs
            .retain(|flag| !nts_build::node_deps::owned_library(flag));
    }
    let needs = &effective_needs;
    check_witness(name, out, native, &tools, &needs.cflags)?;
    let addon = product.kind == "node-addon";
    let shared = product.kind == "shared-library" || addon;
    let library = product.kind == "shared-library" || product.kind == "static-library";
    let pic = library || addon;
    let format = ObjectFormat::of(target);
    refuse_what_this_linker_cannot(name, target, format, addon, wrote.uses_apple())?;
    // An addon needs one header and no library. Asked before anything is
    // compiled, so a missing toolchain is a message rather than forty
    // `node_api.h: No such file` lines.
    let napi = if addon {
        // **Absolute before walking up**, because this climbs four levels out of
        // the output directory to find the project, and `nts build` with no
        // argument makes that `.nts/build/<product>/<target>` -- whose fourth
        // parent is `""`, not the project. So the search for `node_api.h` began
        // and ended in the current directory, and every addon in this tree
        // refused with "add `node-api-headers` to the project" on a checkout
        // that vendors the headers. The same build with an absolute project
        // path worked, which is the fourth time tonight that sentence has been
        // the diagnosis.
        let from = absolute(out);
        let directory = from
            .parent()
            .and_then(Utf8Path::parent)
            .and_then(Utf8Path::parent);
        let project = directory
            .and_then(Utf8Path::parent)
            .unwrap_or_else(|| Utf8Path::new("."));
        Some(napi_include(project).ok_or_else(|| {
            anyhow!(
                "product `{name}` is a Node addon and `node_api.h` was not found. It is a \
                 build dependency: add `node-api-headers` to the project, or set \
                 NTS_NAPI_INCLUDE to a directory holding it"
            )
        })?)
    } else {
        None
    };

    // **A library initialises itself.**
    //
    // Module-level state is set by `module__init`, and a library that leaves
    // that to its consumer has an ABI whose first rule is unenforceable: forget
    // the call and `greeting` is null, which is a wrong answer rather than a
    // link error. The version script below then makes it worse by hiding the
    // symbol, so the consumer could not call it even knowing to.
    //
    // `.init_array` is what the platform provides for exactly this, and it runs
    // before any consumer code. An executable does not get one: `main.c`
    // already calls it, and two calls would evaluate the module twice.
    //
    // **It goes in `program.c`, and the sentence that stood here said it did
    // not have to.** That sentence was "it works the same in an archive", and
    // an archive is exactly where it does not: a static library member is
    // linked only if something already references it, `nts_auto_init` is
    // `static` and so publishes nothing, and a translation unit holding nothing
    // but a constructor can therefore never be referenced. `ld` drops it, the
    // `.init_array` entry goes with it, and module evaluation silently does not
    // happen.
    //
    // Measured 2026-09-23 on a `library.staticNative` whose module scope builds
    // a heap array. One variable separates the two arms:
    //
    //     clang caller.o liblib.a                     SIGSEGV, no nts_auto_init in `nm`
    //     clang caller.o -Wl,--whole-archive liblib.a 12.5, which is the answer
    //
    // A wrong answer rather than a link error, which is the trade the paragraph
    // above refuses to make -- and it was made here, by a comment.
    //
    // `program.c` defines every exported function, so a consumer that reaches
    // this library at all has already pulled that member in and the constructor
    // comes with it. Appended rather than written beside it for exactly that:
    // a file of its own is a member with no reason to be linked. The GTK lane
    // found it; `tests/interop/library-module-state` is the arm that fails
    // without this.
    let sources = wrote.sources.clone();
    if library && wrote.initializes {
        append_library_initialiser(out, &sources, &wrote.initializer)?;
    }

    let cache = ObjectCache::new(cache_dir, &tools);
    let mut objects = Vec::new();
    let with = Compiling {
        cache: &cache,
        tools: &tools,
        cflags: &needs.cflags,
    };
    compile_native(name, out, native, pic, &mut objects, &with)?;
    compile_program(
        name,
        out,
        &sources,
        native,
        pic,
        napi.as_deref(),
        &with,
        &mut objects,
    )?;

    let artifact = out.join(artifact_name(name, product, target));
    if product.kind == "static-library" {
        {
            let mut command = archiver(format);
            command
                .current_dir(out)
                .arg("rcs")
                .arg(native_paths::relative(&artifact, out)?);
            for object in &objects {
                command.arg(native_paths::relative(object, out)?);
            }
            run(command, &format!("archiving `{name}`"))?;
        }
    } else {
        {
            let mut command = tools.link_command(out, shared)?;
            if tools.lto {
                command.args(lto_flags()).args(&tools.cpu_at_link);
            }
            if shared {
                command.arg(if format == ObjectFormat::MachO {
                    "-dynamiclib"
                } else {
                    "-shared"
                });
                // **A Windows DLL is half an artifact without its import
                // library.** The linker emits one either way; unnamed, it takes
                // the first object's name -- this produced `program.c.lib`
                // beside `sdk.dll`, which is the file a consumer links against
                // under a name they could not guess. Named here so the two
                // agree, and reported below because an output nobody is told
                // about reads later as one that was never generated.
                if format == ObjectFormat::Coff {
                    command.arg(format!("-Wl,--out-implib={name}.lib"));
                }
                if !addon {
                    let artifact = artifact_name(name, product, target);
                    hide_all_but_the_exports(&mut command, out, wrote, format, &artifact)?;
                }
                name_the_library(&mut command, name, product, target, format);
            } else if format == ObjectFormat::Coff {
                // An executable's `main.c` defines `wmain` on Windows, as
                // node's entry is, and mingw's runtime starts that one only
                // when told to; without it the link wants `main`.
                command.arg("-municode");
            }
            for object in &objects {
                command.arg(native_paths::relative(object, out)?);
            }
            // Library inputs may add driver flags such as -static. Decide once
            // before those inputs so filtering and final emission agree.
            let scoped = format == ObjectFormat::Elf && node_dependencies::scopes_math(&command);
            match format {
                // libm is part of libSystem there, and the zig-derived sysroot
                // carries no separate `libm.tbd` for `-lm` to find.
                ObjectFormat::MachO => command.arg("-Wl,-dead_strip"),
                ObjectFormat::Elf => {
                    command.arg("-Wl,--gc-sections");
                    if !scoped {
                        command.arg("-lm");
                    }
                    &mut command
                }
                ObjectFormat::Coff => command.args(["-Wl,--gc-sections", "-lm"]),
            };
            // **After our own objects and before `-o`.** A static archive is
            // consumed left to right by the linker, so a `-l` that precedes the
            // objects needing it resolves nothing -- which is the failure mode
            // that reads as "the dependency did not work" rather than as an
            // ordering rule.
            command.args(native_paths::arguments(&needs.libs, out)?);
            command.args(
                binding_link_flags(wrote)
                    .into_iter()
                    .filter(|flag| !nts_build::node_deps::owned_library(flag)),
            );
            command.args(
                loop_host_link_flags(&sources)
                    .into_iter()
                    .filter(|flag| !nts_build::node_deps::owned_library(flag)),
            );
            if let Some(artifacts) = &bundled_node {
                node_dependencies::link(
                    &mut command,
                    artifacts,
                    &tools,
                    &product.kind,
                    out,
                    scoped,
                )?;
            }
            // Swift's runtime, which the Swift objects name through their
            // autolink entries: its stubs in the SDK, and the OS's copy at
            // run time, where every macOS and iOS these targets reach has it.
            if native
                .iter()
                .any(|source| source.path.extension() == Some("swift"))
                && let Some((sdk, _)) = tools.apple_target()
            {
                command
                    .arg(format!("-L{sdk}/usr/lib/swift"))
                    .arg("-Wl,-rpath,/usr/lib/swift");
            }
            command.args(vendored_link_flags(&vendored_frameworks(needs, target)?));
            // --as-needed sees only references already encountered. Resolve
            // math once, after every native and bundled archive, so a later
            // dependency can be the first input that needs it.
            node_dependencies::finish_elf_math(&mut command, scoped);
            // **`--no-undefined` where it can be used**, which is the earliest
            // an unresolved symbol can be caught and the cheapest place to say
            // so. Not for an addon: a `.node` resolves `napi_*` out of the host
            // process at load, so those are legitimately unresolved at link time
            // and there is no library to satisfy them from.
            // ld64 and COFF links already refuse an undefined symbol in a
            // dylib or DLL by default.
            if shared && !addon && format == ObjectFormat::Elf {
                command.arg("-Wl,--no-undefined");
            }
            command
                .arg("-o")
                .arg(native_paths::relative(&artifact, out)?);
            run(command, &format!("linking `{name}`"))?;
            if addon {
                refuse_unresolved(name, &artifact)?;
            }
        }
    }
    if let Some(artifacts) = &bundled_node {
        if product.kind == "static-library" {
            node_dependencies::merge(artifacts, &artifact)?;
        }
        node_dependencies::notices(artifacts, out)?;
    }
    ship_vendored(&vendored_frameworks(needs, target)?, out)?;
    // The Windows App SDK's bootstrapper, which the runtime loads from beside
    // the program to find the SDK installed on the machine (`nts_winrt.c`),
    // and what else the SDK loads from there (`winrt::shipped`).
    if wrote.winappsdk {
        for file in bind_winmd::winrt::shipped()? {
            let beside = out.join(file.file_name().unwrap_or_default());
            std::fs::copy(&file, &beside)
                .with_context(|| format!("copying {file} beside `{name}`"))?;
        }
    }
    Ok(artifact)
}

/// An addon that would fail to load is not an artifact.
///
/// The linker cannot enforce this one -- see above -- so it is checked after the
/// fact, and it is worth checking rather than trusting: `emit-c --napi` emits a
/// call to `nts_napi_set_env`, which is **defined in `runtime/node/internal`**
/// and so is present for every node module in this tree and absent from a
/// standalone addon. The `.node` linked, exited zero, and died on `require` with
/// `symbol lookup error: undefined symbol: nts_napi_set_env`.
///
/// A build that writes a file nothing can load has half-emitted, which is the
/// one thing this command must not do.
/// The linker vocabulary a target's artifacts are written in.
///
/// **One answer to one question**, rather than a flag per format: every `-Wl,--`
/// spelling in `link_c` is GNU ld's, which `ld64` rejects as an unknown
/// argument and a COFF link can accept and ignore. Two booleans over three
/// formats would leave a fourth state that means nothing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ObjectFormat {
    Elf,
    MachO,
    Coff,
}

impl ObjectFormat {
    fn of(target: &nts_build::config::Target) -> Self {
        match target.os.as_str() {
            "macos" | "ios" => Self::MachO,
            "windows" => Self::Coff,
            _ => Self::Elf,
        }
    }
}

/// The C ABI a target's native code is laid out and called by. One answer per
/// OS, beside `ObjectFormat::of`, and the only place the CLI decides it.
/// The C ABIs of `product`'s targets; the host's for a product that names
/// none.
fn product_abis(product: &nts_build::config::Product) -> nts_core::hir::native::Targets {
    let abis: Vec<_> = product
        .targets
        .iter()
        .map(|target| native_abi(&target.os, target.arch.as_deref().unwrap_or(host_arch())))
        .collect();
    if abis.is_empty() {
        nts_core::hir::native::Targets::only(nts_core::hir::HOST)
    } else {
        nts_core::hir::native::Targets::of(&abis)
    }
}

/// The C data models a command that builds no product checks a program
/// against (`nts facts`, `nts hir`): every target of every product the config
/// beside `tsconfig` declares, since any of them may be built from it; the
/// host's where there is no config.
fn configured_abis(tsconfig: &Utf8Path) -> Result<nts_core::hir::native::Targets> {
    let host = nts_core::hir::native::Targets::only(nts_core::hir::HOST);
    let Some(path) = nts_build::config::beside(tsconfig) else {
        return Ok(host);
    };
    let resolved = nts_build::config::resolve(&path)?;
    let abis: Vec<_> = resolved
        .products
        .values()
        .flat_map(|product| product_abis(product).rows())
        .collect();
    Ok(if abis.is_empty() {
        host
    } else {
        nts_core::hir::native::Targets::of(&abis)
    })
}

fn native_abi(os: &str, arch: &str) -> nts_core::hir::native::NativeAbi {
    nts_core::hir::native::NativeAbi::of(os, arch)
}

/// The LLVM backend's target: the data model `native_abi` gives, the arch,
/// which with it decides how a record crosses a call, and whether it is
/// Apple's, whose arm64 convention is its own.
fn llvm_platform(os: &str, arch: &str) -> nts_codegen_llvm::Platform {
    let abi = native_abi(os, arch);
    let darwin = matches!(os, "macos" | "ios");
    let arch = if arch == "aarch64" {
        nts_codegen_llvm::Arch::Aarch64
    } else {
        nts_codegen_llvm::Arch::X86_64
    };
    nts_codegen_llvm::Platform { abi, arch, darwin }
}

/// Refused before anything compiles. A `.node` off ELF resolves `napi_*` from
/// its host a way this link does not write -- `-undefined dynamic_lookup` on a
/// Mac, an import library for `node.exe` on Windows -- and the
/// unresolved-symbol check after the link reads ELF (`nm -D`). An addon that
/// linked without both would be unchecked.
fn refuse_an_addon_off_elf(name: &str, target: &nts_build::config::Target) -> Result<()> {
    bail!(
        "product `{name}` is a Node addon for {}, and addons are built for Linux \
         only so far: the link has to resolve `napi_*` from the host process (on \
         a Mac with `-undefined dynamic_lookup`, on Windows against node's import \
         library), and the unresolved-symbol check reads ELF only",
        target.id
    )
}

/// The two products this linker is refused before anything compiles: a Node
/// addon off ELF (`refuse_an_addon_off_elf`), and Objective-C off Apple.
///
/// An Objective-C message has a runtime to be sent through, and only Apple's
/// is linked here. The GNU runtime, `libobjc2`, would answer the same calls, but
/// nothing in this build finds or tests it, so it is refused by name, not
/// attempted.
fn refuse_what_this_linker_cannot(
    name: &str,
    target: &nts_build::config::Target,
    format: ObjectFormat,
    addon: bool,
    apple: bool,
) -> Result<()> {
    if addon && format != ObjectFormat::Elf {
        refuse_an_addon_off_elf(name, target)?;
    }
    if apple && format != ObjectFormat::MachO {
        bail!(
            "product `{name}` sends Objective-C messages (`@ntsSelector`) or links an Apple \
             framework (`@ntsFramework`), and targets {}, which has neither. Build it for macOS",
            target.id
        )
    }
    Ok(())
}

/// What the program's loop hosts link against.
///
/// The libuv host is a translation unit like any other, so its presence in what
/// was written is the question -- not the product kind, and not a flag somebody
/// remembers. The same rule gives the run-loop adapter its framework.
fn loop_host_link_flags(sources: &[String]) -> Vec<String> {
    let mut flags = Vec::new();
    if sources
        .iter()
        .any(|s| s == nts_codegen_c::UV_HOST_SOURCE_NAME)
    {
        flags.push("-luv".to_owned());
    }
    if sources
        .iter()
        .any(|s| s == nts_codegen_c::CF_HOST_SOURCE_NAME)
    {
        flags.extend(["-framework".to_owned(), "CoreFoundation".to_owned()]);
    }
    // The Windows Runtime's API sets, which every Windows 10 and 11 has: no
    // redistributable, and nothing but `api-ms-win-core-winrt-*` imported.
    if sources
        .iter()
        .any(|s| s == nts_codegen_c::WINRT_SOURCE_NAME)
    {
        flags.extend([
            "-lapi-ms-win-core-winrt-l1-1-0".to_owned(),
            "-lapi-ms-win-core-winrt-string-l1-1-0".to_owned(),
        ]);
    }
    flags
}

/// `-lobjc` for a program that sends messages, each framework its bindings
/// name (messages or C functions alike), and each C library (`@ntsLibrary`).
fn binding_link_flags(wrote: &Wrote) -> Vec<String> {
    let mut flags = if wrote.objc {
        vec!["-lobjc".to_owned()]
    } else {
        Vec::new()
    };
    for framework in &wrote.frameworks {
        flags.push("-framework".to_owned());
        flags.push(framework.clone());
    }
    flags.extend(wrote.libraries.iter().map(|library| format!("-l{library}")));
    flags
}

/// **An archive's index is per format.** GNU `ar` writes a `/` symbol table
/// Apple's linkers do not read as one; `llvm-ar --format=darwin` writes
/// `__.SYMDEF`, which they do. On a Mac, `ar` is Apple's and already right.
/// A `.lib` is written in COFF's archive format, which is what MSVC's
/// `link.exe` expects as well as lld.
fn archiver(format: ObjectFormat) -> std::process::Command {
    let spelling = match format {
        ObjectFormat::MachO if host_os() != "macos" => "--format=darwin",
        ObjectFormat::Coff => "--format=coff",
        _ => return std::process::Command::new("ar"),
    };
    let mut command = std::process::Command::new("llvm-ar");
    command.arg(spelling);
    command
}

/// The name a shared library records for whoever loads it.
///
/// A dylib always records one: the path a consumer will load it from. Left
/// alone that is the build directory, which exists on no machine the library
/// ships to; `@rpath` defers it to the consumer, which is what `soname` means
/// on ELF -- where it is written only when the product names one. A DLL is
/// loaded by its file name, which `artifact_name` already takes from `soname`.
fn name_the_library(
    command: &mut std::process::Command,
    name: &str,
    product: &nts_build::config::Product,
    target: &nts_build::config::Target,
    format: ObjectFormat,
) {
    match format {
        ObjectFormat::MachO => {
            let file = product
                .soname
                .clone()
                .unwrap_or_else(|| artifact_name(name, product, target));
            command.arg(format!("-Wl,-install_name,@rpath/{file}"));
        }
        ObjectFormat::Elf => {
            if let Some(soname) = &product.soname {
                command.arg(format!("-Wl,-soname,{soname}"));
            }
        }
        ObjectFormat::Coff => {}
    }
}

fn refuse_unresolved(name: &str, artifact: &Utf8Path) -> Result<()> {
    let Ok(listed) = std::process::Command::new("nm")
        .args(["-D", "-u"])
        .arg(artifact.as_str())
        .output()
    else {
        // No `nm` is not a build failure. It is one fewer check, said once.
        eprintln!("no `nm`, so `{name}` was not checked for unresolved symbols");
        return Ok(());
    };
    let text = String::from_utf8_lossy(&listed.stdout);
    let unresolved: Vec<&str> = text
        .lines()
        .filter_map(|line| line.split_whitespace().nth(1))
        // A versioned symbol names the library it comes from, so it is resolved.
        // The `napi_` family comes from the host, and the rest are the weak
        // symbols every shared object on this platform carries.
        .filter(|symbol| {
            !symbol.contains('@')
                && !symbol.starts_with("napi_")
                && !symbol.starts_with("node_api")
                && !symbol.starts_with("__")
                && !symbol.starts_with("_ITM_")
                && !symbol.starts_with("_Jv_")
                && !symbol.starts_with("_Unwind")
        })
        .collect();
    if unresolved.is_empty() {
        return Ok(());
    }
    bail!(
        "`{name}` links but cannot load: {} unresolved symbol(s), starting with `{}`. \
         A `.node` resolves the `napi_` family out of the host process; anything else \
         undefined is missing from the build",
        unresolved.len(),
        unresolved[0]
    )
}

/// Where artifacts land: `--out <dir>`, or `.nts/build` beside the project.
///
/// **Where output goes is the caller's business** in a way that backend, shape
/// and surface are not -- those are the config's. Every `build.sh` in this tree
/// takes an output directory as `$1` so a gate run can put one example's results
/// somewhere of its own, and a build tool insisting on `.nts/build` would be
/// telling its caller where its own scratch space is.
fn output_root(rest: &[String], tsconfig: &Utf8Path) -> Utf8PathBuf {
    rest.iter()
        .position(|arg| arg == "--out")
        .and_then(|at| rest.get(at + 1))
        .map_or_else(
            || {
                tsconfig
                    .parent()
                    .unwrap_or_else(|| Utf8Path::new("."))
                    .join(".nts")
                    .join("build")
            },
            Utf8PathBuf::from,
        )
}

/// Where compiled objects are kept between builds.
///
/// **On unless turned off**, which is the opposite of how this started. The
/// config reserved `build.cache` and nothing read it, so a config declaring
/// nothing got no cache -- and the common project paid 0.96s per build to
/// recompile a runtime that had not changed. A build tool whose caching is
/// opt-in is one whose default is the slow one.
///
/// `local: false` turns it off, which is what a build that must not reuse
/// anything needs.
fn cache_directory(
    tsconfig: &Utf8Path,
    resolved: &nts_build::config::Resolved,
) -> Option<Utf8PathBuf> {
    let settings = resolved
        .build
        .as_ref()
        .and_then(|build| build.cache.as_ref());
    (settings.and_then(|cache| cache.local) != Some(false)).then(|| {
        tsconfig
            .parent()
            .unwrap_or_else(|| Utf8Path::new("."))
            .join(
                settings
                    .and_then(|cache| cache.directory.as_deref())
                    .unwrap_or(".nts/cache"),
            )
    })
}

/// A compiled object kept between builds, and what decides it is still valid.
///
/// **Measured before built.** A build of `tests/programs/library` is 1.10s, of which
/// compiling `nts_runtime.c` is **0.96s** -- the emit is 0.06, the config
/// evaluation 0.02, the program's own compile 0.02 and the link 0.02. The
/// runtime is the same translation unit on every build of every project, and
/// recompiling it was the whole cost. Nothing else here was worth caching, and a
/// general action cache would have been the wrong shape for what the numbers
/// said.
///
/// **Re-measured on 2026-09-17 and the claim holds**: the same project builds
/// cold in **1.109s** and, with this cache warm and the snapshot cache hitting,
/// in **0.060s**. Recorded because a dated number that nobody re-runs becomes a
/// claim about a tree that no longer exists -- and this one turned out to be
/// still true, which is worth writing down for the same reason a refutation
/// would be.
///
///     cold                 1.109s    neither cache
///     objects only         0.074s    this cache
///     both                 0.060s
///
/// The decomposition on a *larger* project is the one that shows what each is
/// worth, because `tests/programs/library` is small enough that the frontend is
/// cheap: `tests/workspace/apps/linux` goes 1.416s cold, 0.291s on this
/// cache alone, 0.112s on both.
///
/// # What makes an entry valid
///
/// The key is the source, the command line, and the compiler's version string,
/// which stands for the system headers. **Not the project's headers**, and the
/// first version's mistake was including them: it hashed every `.h` beside the
/// output, so adding one function to `main.ts` changed `program.h`, changed the
/// key of *every* object, and recompiled a runtime that does not include
/// `program.h` at all. A rebuild after a one-line edit cost the full 1.14s.
///
/// So validity is a **dependency list**, recorded beside the entry the first
/// time it is built: `-MMD` names exactly the headers that translation unit
/// read, and the entry is good while each still hashes to what it did. That is
/// the question "has anything this file reads changed", asked of the files it
/// actually reads.
struct ObjectCache {
    directory: Option<Utf8PathBuf>,
    /// The compiler's version string, standing in for the system headers.
    compiler: u64,
}

/// One cached compile: where the object is, and what it was built against.
struct Entry {
    object: Utf8PathBuf,
    deps: Utf8PathBuf,
}

fn hash_of(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = rustc_hash::FxHasher::default();
    bytes.hash(&mut hasher);
    hasher.finish()
}

impl ObjectCache {
    /// **Keyed on the toolchain's identity as well as its version banner.**
    /// `zig cc -target x86_64-windows-gnu --version` and `zig cc -target
    /// aarch64-linux-gnu --version` print the same string, so hashing the
    /// banner alone would let an object built for Windows answer for Linux --
    /// a cache hit across platforms, which is the worst kind because the
    /// artifact links and is wrong.
    fn new(enabled: Option<&Utf8Path>, tools: &Toolchain) -> Self {
        let banner = tools
            .command()
            .arg("--version")
            .output()
            .map_or(0, |output| hash_of(&output.stdout));
        let compiler = banner ^ hash_of(tools.key().as_bytes());
        Self {
            directory: enabled.map(Utf8Path::to_path_buf),
            compiler,
        }
    }

    fn entry(
        &self,
        source: &Utf8Path,
        arguments: &[String],
        directory: &Utf8Path,
    ) -> Option<Entry> {
        use std::hash::{Hash, Hasher};
        let cache_directory = self.directory.as_ref()?;
        let mut hasher = rustc_hash::FxHasher::default();
        self.compiler.hash(&mut hasher);
        // Relative argv must not share a cache entry across include-search roots.
        directory.hash(&mut hasher);
        std::fs::read(source).ok()?.hash(&mut hasher);
        arguments.hash(&mut hasher);
        let key = format!("{:016x}", hasher.finish());
        Some(Entry {
            object: cache_directory.join(format!("{key}.o")),
            deps: cache_directory.join(format!("{key}.deps")),
        })
    }

    /// The entry for a compile of a whole module -- Swift's -- whose inputs
    /// are several files, each hashed into the key as a source is.
    fn module_entry(&self, inputs: &[&Utf8Path], arguments: &[String]) -> Option<Entry> {
        use std::hash::{Hash, Hasher};
        let directory = self.directory.as_ref()?;
        let mut hasher = rustc_hash::FxHasher::default();
        for input in inputs {
            input.hash(&mut hasher);
            std::fs::read(input).ok()?.hash(&mut hasher);
        }
        arguments.hash(&mut hasher);
        let key = format!("{:016x}", hasher.finish());
        Some(Entry {
            object: directory.join(format!("{key}.o")),
            deps: directory.join(format!("{key}.deps")),
        })
    }

    /// Record `inputs` as what the entry was built against, as [`record`]
    /// does from a depfile: the next build reuses it while they hash the
    /// same.
    fn record_inputs(entry: &Entry, inputs: &[&Utf8Path]) {
        let mut recorded = String::new();
        for path in inputs {
            if let Ok(bytes) = std::fs::read(path) {
                use std::fmt::Write;
                let _ = writeln!(recorded, "{:016x} {path}", hash_of(&bytes));
            }
        }
        drop(std::fs::create_dir_all(
            entry.object.parent().unwrap_or(Utf8Path::new(".")),
        ));
        drop(std::fs::write(&entry.deps, recorded));
    }

    /// Whether every file the entry was built against still hashes the same.
    fn current(entry: &Entry) -> bool {
        let Ok(recorded) = std::fs::read_to_string(&entry.deps) else {
            return false;
        };
        recorded.lines().all(|line| {
            line.split_once(' ').is_some_and(|(hash, path)| {
                std::fs::read(path).is_ok_and(|bytes| format!("{:016x}", hash_of(&bytes)) == hash)
            })
        })
    }

    /// Record what a compile read, from the depfile `-MMD` wrote.
    fn record(entry: &Entry, depfile: &Utf8Path, directory: &Utf8Path) {
        let Ok(text) = std::fs::read_to_string(depfile) else {
            return;
        };
        // Make syntax: `target: a b \<newline> c`. The target half is before
        // the first colon and is not a dependency.
        let listed = text.split_once(':').map_or("", |(_, rest)| rest);
        let mut recorded = String::new();
        for path in listed.split_whitespace().filter(|word| *word != "\\") {
            let path = directory.join(path);
            if let Ok(bytes) = std::fs::read(&path) {
                use std::fmt::Write;
                let _ = writeln!(recorded, "{:016x} {path}", hash_of(&bytes));
            }
        }
        drop(std::fs::create_dir_all(
            entry.object.parent().unwrap_or(Utf8Path::new(".")),
        ));
        drop(std::fs::write(&entry.deps, recorded));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod module_cache_tests {
    use super::{Entry, ObjectCache, Toolchain, compile_one};

    /// A no-SONAME dependency records its argv spelling in `DT_NEEDED`.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_absolute_shared_library_loads_from_another_directory() {
        if !std::process::Command::new("clang")
            .arg("--version")
            .output()
            .is_ok_and(|out| out.status.success())
        {
            assert!(
                std::env::var_os("NTS_TESTS_REQUIRE_TOOLING").is_none(),
                "clang is required"
            );
            eprintln!("SKIP absolute shared library: clang is not available");
            return;
        }
        let root = crate::scratch::ScratchDir::path_in_target("nts-no-soname");
        let build = root.join("build");
        let elsewhere = root.join("elsewhere/deeper");
        std::fs::create_dir_all(&build).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(
            root.join("dependency.c"),
            "int nts_dependency(void) { return 42; }\n",
        )
        .unwrap();
        std::fs::write(
            build.join("main.c"),
            "int nts_dependency(void); int main(void) { return nts_dependency() != 42; }\n",
        )
        .unwrap();
        let tools = Toolchain {
            family: std::cell::OnceCell::new(),
            program: "clang".to_owned(),
            leading: Vec::new(),
            link: Vec::new(),
            linker: None,
            lto: false,
            cpu: Vec::new(),
            cpu_at_link: Vec::new(),
        };
        // ELF accepts these filenames too, so Linux exercises all supported
        // shared-library spellings without needing a second platform.
        for filename in [
            "libdependency.so",
            "libdependency.so.1",
            "libdependency.1.dylib",
        ] {
            let dependency = root.join(filename);
            let compiled = std::process::Command::new("clang")
                .args(["-shared", "-fPIC"])
                .arg(root.join("dependency.c"))
                .arg("-o")
                .arg(&dependency)
                .output()
                .unwrap();
            assert!(
                compiled.status.success(),
                "{}",
                String::from_utf8_lossy(&compiled.stderr)
            );
            let linked = tools
                .link_command(&build, false)
                .unwrap()
                .arg("main.c")
                .args(super::native_paths::arguments(&[dependency.to_string()], &build).unwrap())
                .args(["-o", "program"])
                .output()
                .unwrap();
            assert!(
                linked.status.success(),
                "{}",
                String::from_utf8_lossy(&linked.stderr)
            );
            let run = std::process::Command::new(build.join("program"))
                .current_dir(&elsewhere)
                .output()
                .unwrap();
            assert!(
                run.status.success(),
                "{filename}: {}",
                String::from_utf8_lossy(&run.stderr)
            );
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_shared_compile_cache_keeps_each_build_directorys_headers() {
        let available = std::process::Command::new("clang")
            .arg("--version")
            .output()
            .is_ok_and(|output| output.status.success());
        if !available {
            assert!(
                std::env::var_os("NTS_TESTS_REQUIRE_TOOLING").is_none(),
                "clang is required"
            );
            eprintln!("SKIP shared native cache: clang is not available");
            return;
        }
        let root = crate::scratch::ScratchDir::path_in_target("nts-native-cache-dirs");
        let tools = Toolchain {
            family: std::cell::OnceCell::new(),
            program: "clang".to_owned(),
            leading: Vec::new(),
            link: Vec::new(),
            linker: None,
            lto: false,
            cpu: Vec::new(),
            cpu_at_link: Vec::new(),
        };
        let cache = ObjectCache::new(Some(&root.join("cache")), &tools);
        for (directory, answer) in [("left", 17), ("right", 23)] {
            let directory = root.join(directory);
            std::fs::create_dir_all(&directory).unwrap();
            let source = directory.join("program.c");
            let binary = directory.join("program");
            std::fs::write(
                &source,
                "#include \"answer.h\"\nint main(void) { return ANSWER; }\n",
            )
            .unwrap();
            std::fs::write(
                directory.join("answer.h"),
                format!("#define ANSWER {answer}\n"),
            )
            .unwrap();
            let arguments = [source.to_string(), "-o".to_owned(), binary.to_string()];
            compile_one(
                &cache,
                &tools,
                &directory,
                &source,
                &binary,
                &arguments,
                "shared-cache control",
            )
            .unwrap();
            assert_eq!(
                std::process::Command::new(&binary).status().unwrap().code(),
                Some(answer),
                "the cached compile used another directory's header"
            );
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A whole module's entry is current while every input hashes the same,
    /// and its key follows their contents: an edited header is a miss, not a
    /// stale object. A cache that never hits passes every build test, so
    /// this asserts the hit.
    #[test]
    fn a_module_is_reused_until_an_input_changes() {
        let dir = crate::scratch::ScratchDir::path_in_target("nts-module-cache");
        std::fs::create_dir_all(&dir).unwrap();
        let (source, header) = (dir.join("Greeter.swift"), dir.join("Greeter.h"));
        std::fs::write(&source, "@objc public class Greeter {}\n").unwrap();
        std::fs::write(&header, "@interface Base\n@end\n").unwrap();
        let cache = ObjectCache {
            directory: Some(dir.join("cache")),
            compiler: 0,
        };
        let key = ["Greeter".to_owned(), "x86_64-apple-macos13".to_owned()];
        let inputs = [source.as_path(), header.as_path()];
        let entry: Entry = cache.module_entry(&inputs, &key).unwrap();
        ObjectCache::record_inputs(&entry, &inputs);
        assert!(
            ObjectCache::current(&entry),
            "an unchanged module was not reused"
        );
        let again = cache.module_entry(&inputs, &key).unwrap();
        assert_eq!(
            again.object, entry.object,
            "the same inputs keyed another entry"
        );
        std::fs::write(&header, "@interface Base\n- (void)wave;\n@end\n").unwrap();
        assert!(
            !ObjectCache::current(&entry),
            "an edited header left the old object current"
        );
        assert_ne!(
            cache.module_entry(&inputs, &key).unwrap().object,
            entry.object,
            "an edited header keyed the old entry"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// Compile one translation unit, reusing the object when nothing it reads has
/// changed.
///
/// A hit is a copy rather than a hardlink: a hardlinked object shares inodes
/// with the cache, and a later build writing through the link would corrupt an
/// entry every other project reads.
fn compile_one(
    cache: &ObjectCache,
    tools: &Toolchain,
    directory: &Utf8Path,
    source: &Utf8Path,
    object: &Utf8Path,
    arguments: &[String],
    what: &str,
) -> Result<()> {
    let directory = native_paths::absolute(directory)?;
    let arguments = native_paths::arguments(arguments, &directory)?;
    let entry = cache.entry(source, &arguments, &directory);
    if let Some(entry) = &entry
        && entry.object.exists()
        && ObjectCache::current(entry)
    {
        std::fs::copy(&entry.object, object)
            .with_context(|| format!("reusing {}", entry.object))?;
        return Ok(());
    }
    let depfile = Utf8PathBuf::from(format!("{object}.d"));
    let mut command = tools.command_in(&directory)?;
    command.args(&arguments);
    if entry.is_some() {
        command
            .args(["-MMD", "-MF"])
            .arg(native_paths::relative(&depfile, &directory)?);
    }
    run(command, what)?;
    if let Some(entry) = &entry {
        drop(std::fs::create_dir_all(
            entry.object.parent().unwrap_or(Utf8Path::new(".")),
        ));
        // A cache that cannot be written is not a build failure. It is the
        // build it would have been without one.
        if std::fs::copy(object, &entry.object).is_ok() {
            ObjectCache::record(entry, &depfile, &directory);
        }
    }
    Ok(())
}

/// Module evaluation when a library loads, appended to the program's own unit.
///
/// Appended rather than written beside it: an archive member nothing references
/// is not linked, and a unit holding only a constructor never is. The GTK lane
/// found it; `tests/interop/library-module-state` is the arm that fails
/// without this. For an LLVM module the constructor is `llvm.global_ctors`,
/// which is what clang makes of the attribute.
fn append_library_initialiser(out: &Utf8Path, sources: &[String], initializer: &str) -> Result<()> {
    let ir = sources.iter().any(|source| source == PROGRAM_IR_NAME);
    let (program, text) = if ir {
        (
            out.join(PROGRAM_IR_NAME),
            format!(
                "\n; Generated by nts. Runs module evaluation when the library loads.\n\
             @llvm.global_ctors = appending global [1 x {{ i32, ptr, ptr }}] [{{ i32, ptr, ptr }} {{ i32 65535, ptr @nts_auto_init, ptr null }}]\n\
             define internal void @nts_auto_init() {{\n  call void @{initializer}()\n  ret void\n}}\n"
            ),
        )
    } else {
        (
            out.join(PROGRAM_SOURCE_NAME),
            format!(
                "\n/* Generated by nts. Runs module evaluation when the library loads.\n\
               Here rather than in a file of its own: an archive member nothing\n\
               references is not linked, and a unit holding only a constructor\n\
               never is. */\n\
             __attribute__((constructor)) static void nts_auto_init(void) {{ {initializer}(); }}\n"
            ),
        )
    };
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&program)
        .with_context(|| format!("opening {program} to append the library initialiser"))?;
    std::io::Write::write_all(&mut file, text.as_bytes())
        .with_context(|| format!("appending the library initialiser to {program}"))
}

/// Compile the package's own C alongside the program's.
///
/// `sources({ dir })` is a directory of translation units a person wrote, and
/// the only thing separating them from the generated ones is that. Its own
/// directory is on the include path, because a header beside a `.c` is how C is
/// written.
#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn compile_native(
    name: &str,
    out: &Utf8Path,
    native: &[NativeSource],
    pic: bool,
    objects: &mut Vec<Utf8PathBuf>,
    with: &Compiling<'_>,
) -> Result<()> {
    // A module's Swift is compiled whole into one object, as a SwiftPM
    // target is: a directory of it, or a library's -- with the library's
    // Objective-C as the module it sees as its own, where it has both.
    let mut swift: std::collections::BTreeMap<&str, (Vec<std::path::PathBuf>, &NativeSource)> =
        std::collections::BTreeMap::new();
    for source in native
        .iter()
        .filter(|source| source.path.extension() == Some("swift"))
    {
        swift
            .entry(source.module.as_str())
            .or_insert_with(|| (Vec::new(), source))
            .0
            .push(source.path.clone().into_std_path_buf());
    }
    if !swift.is_empty() {
        let (sdk, triple) = with.tools.apple_target().ok_or_else(|| {
            anyhow!("`{name}` has Swift to compile and no Apple target to compile it for")
        })?;
        let toolchain = crate::swift::toolchain()?;
        let target = crate::swift::Target {
            sdk: std::path::Path::new(&sdk),
            triple: &triple,
        };
        for (module, (sources, first)) in &swift {
            let headers: Vec<std::path::PathBuf> = first
                .headers
                .iter()
                .map(|header| header.clone().into_std_path_buf())
                .collect();
            let search: Vec<std::path::PathBuf> = first
                .include
                .iter()
                .map(|directory| directory.clone().into_std_path_buf())
                .collect();
            let imported: Vec<(&str, Vec<std::path::PathBuf>)> = first
                .imports
                .iter()
                .map(|(name, headers)| {
                    (
                        name.as_str(),
                        headers
                            .iter()
                            .map(|header| header.clone().into_std_path_buf())
                            .collect(),
                    )
                })
                .collect();
            let imports: Vec<crate::swift::Clang<'_>> = imported
                .iter()
                .map(|(name, headers)| crate::swift::Clang { name, headers })
                .collect();
            let unit = crate::swift::Module {
                name: module,
                sources,
                headers: &headers,
                search: &search,
                imports: &imports,
            };
            // Reused while every file it reads hashes the same, as a C
            // source's object is: its Swift, its own headers and those of the
            // modules it imports -- and the SDK and toolchain, in the key. A
            // module recompiled whole on every build was most of a rebuild.
            let inputs: Vec<&Utf8Path> = native
                .iter()
                .filter(|source| {
                    source.module == *module && source.path.extension() == Some("swift")
                })
                .map(|source| source.path.as_path())
                .chain(first.headers.iter().map(Utf8PathBuf::as_path))
                .chain(
                    first
                        .imports
                        .iter()
                        .flat_map(|(_, headers)| headers.iter().map(Utf8PathBuf::as_path)),
                )
                .collect();
            let key = [
                (*module).to_owned(),
                triple.clone(),
                sdk.clone(),
                toolchain.identity(),
            ];
            let entry = with.cache.module_entry(&inputs, &key);
            let cached = entry
                .as_ref()
                .filter(|entry| entry.object.exists() && ObjectCache::current(entry));
            let object = out.join(format!("{module}.swift.o"));
            // Its Objective-C reaches its Swift through the header Swift
            // writes, `#import "Mix-Swift.h"` or `<Mix/Mix-Swift.h>`, as
            // Xcode's derived sources have it: both are on the include path
            // (`out`) before a `.m` of it compiles.
            if !headers.is_empty() {
                let nested = out.join(module);
                std::fs::create_dir_all(&nested).with_context(|| format!("creating {nested}"))?;
                let header = out.join(format!("{module}-Swift.h"));
                match cached {
                    Some(entry) if entry.object.with_extension("h").exists() => {
                        std::fs::copy(entry.object.with_extension("h"), &header)
                            .with_context(|| format!("reusing {header}"))?;
                    }
                    _ => toolchain.objc_header(&unit, target, header.as_std_path())?,
                }
                std::fs::copy(&header, nested.join(format!("{module}-Swift.h")))
                    .with_context(|| format!("copying {header}"))?;
            }
            if let Some(entry) = cached {
                std::fs::copy(&entry.object, &object)
                    .with_context(|| format!("reusing {}", entry.object))?;
            } else {
                toolchain.compile(&unit, target, object.as_std_path())?;
                if let Some(entry) = &entry {
                    // A cache that cannot be written is not a build failure.
                    ObjectCache::record_inputs(entry, &inputs);
                    drop(std::fs::copy(&object, &entry.object));
                    if !headers.is_empty() {
                        drop(std::fs::copy(
                            out.join(format!("{module}-Swift.h")),
                            entry.object.with_extension("h"),
                        ));
                    }
                }
            }
            objects.push(object);
        }
    }
    for NativeSource {
        directory,
        path: source,
        include,
        object,
        ..
    } in native
        .iter()
        .filter(|source| source.path.extension() != Some("swift"))
    {
        let object = out.join(object);
        if let Some(parent) = object.parent() {
            std::fs::create_dir_all(parent).with_context(|| format!("creating {parent}"))?;
        }
        // Objective-C under ARC with blocks, as Xcode compiles a `.m`: the
        // project's classes count their objects as the program's do.
        let language: &[&str] = if source.extension() == Some("m") {
            &["-x", "objective-c", "-fobjc-arc", "-fblocks"]
        } else {
            &["-std=c11"]
        };
        let mut arguments: Vec<String> = language
            .iter()
            .chain(&["-O2", "-ffunction-sections", "-fdata-sections"])
            .map(|flag| (*flag).to_owned())
            .collect();
        arguments.push("-I".to_owned());
        arguments.push(directory.to_string());
        for directory in include {
            arguments.push("-I".to_owned());
            arguments.push(directory.to_string());
        }
        arguments.push("-I".to_owned());
        arguments.push(out.to_string());
        if pic {
            arguments.push("-fPIC".to_owned());
        }
        // A dependency's include directories, which is the half of `pkg-config`
        // that a compile needs and a link does not.
        arguments.extend(with.cflags.iter().cloned());
        arguments.extend([
            "-c".to_owned(),
            source.to_string(),
            "-o".to_owned(),
            object.to_string(),
        ]);
        compile_one(
            with.cache,
            with.tools,
            out,
            source,
            &object,
            &arguments,
            &format!("compiling {source} for `{name}`"),
        )?;
        objects.push(object);
    }
    Ok(())
}

/// What the file is called.
///
/// `soname` overrides it where a library must match a name it did not choose;
/// otherwise it is derived, which is what that field's documentation promises.
/// **The extension is the target's, not the host's.** A `windows` product built
/// here used to come out `libsdk.so` -- an ELF shared object under a Linux
/// name, for a platform that loads neither. That was invisible while
/// `target.windows()` defaulted to the llvm backend and refused before reaching
/// this, which is the shape of a bug kept alive by an unrelated refusal.
///
/// `soname` still wins where it is given: a library that must match a name it
/// did not choose is exactly what that field is for.
fn artifact_name(
    name: &str,
    product: &nts_build::config::Product,
    target: &nts_build::config::Target,
) -> String {
    let windows = target.os == "windows";
    let apple = matches!(target.os.as_str(), "macos" | "ios");
    match product.kind.as_str() {
        "shared-library" => product.soname.clone().unwrap_or_else(|| {
            if windows {
                format!("{name}.dll")
            } else if apple {
                format!("lib{name}.dylib")
            } else {
                format!("lib{name}.so")
            }
        }),
        "static-library" if windows => format!("{name}.lib"),
        "static-library" => format!("lib{name}.a"),
        "node-addon" => format!("{name}.node"),
        _ if windows => format!("{name}.exe"),
        _ => name.to_owned(),
    }
}

/// Narrow a shared library's dynamic symbol table to what the entry exports.
///
/// **An addon is not given this treatment**, which is why the caller decides
/// rather than this function. What an addon publishes is
/// `napi_register_module_v1`, which node looks up by name after `dlopen`; its
/// TypeScript exports are reached through the registration rather than as
/// symbols, so hiding everything but the entry's exports would hide exactly the
/// one that matters.
fn hide_all_but_the_exports(
    command: &mut std::process::Command,
    out: &Utf8Path,
    wrote: &Wrote,
    format: ObjectFormat,
    artifact: &str,
) -> Result<()> {
    if format == ObjectFormat::Coff {
        // **A COFF link accepts a version script and ignores it.** Measured:
        // `zig cc -shared -Wl,--version-script=` exited 0 with a DLL exporting
        // every function -- the hidden one too -- plus the CRT's `_CRT_INIT`
        // and `atexit`. A module-definition file is COFF's spelling of the
        // same set: the export table is exactly its names, and a name no
        // symbol answers to fails the link (`undefined symbol: nosuch`), the
        // check `--no-undefined-version` adds below for GNU ld.
        let definitions = out.join("exports.def");
        let mut text = String::from("EXPORTS\n");
        for symbol in &wrote.published {
            text.push_str("  ");
            text.push_str(symbol);
            text.push('\n');
        }
        std::fs::write(&definitions, text).with_context(|| format!("writing {definitions}"))?;
        command.arg(native_paths::relative(&definitions, out)?);
    } else if format == ObjectFormat::MachO {
        // ld64 has no version scripts. An exported-symbols list is the same
        // set, in Mach-O's spelling of a C name (a leading underscore), and a
        // name in it that no symbol answers to is already an error there --
        // the check `--no-undefined-version` adds below for GNU ld.
        let list = out.join("exports.list");
        let mut text = String::new();
        for symbol in &wrote.published {
            text.push('_');
            text.push_str(symbol);
            text.push('\n');
        }
        std::fs::write(&list, text).with_context(|| format!("writing {list}"))?;
        command.arg(format!(
            "-Wl,-exported_symbols_list,{}",
            native_paths::relative(&list, out)?
        ));
    } else {
        let script = out.join("exports.map");
        std::fs::write(
            &script,
            version_script(Some(&version_node(artifact)), &wrote.published),
        )
        .with_context(|| format!("writing {script}"))?;
        command.arg(format!(
            "-Wl,--version-script={}",
            native_paths::relative(&script, out)?
        ));
        // **A name in the script that no symbol answers to is an error, not a
        // no-op.** By default `ld` accepts an unmatched pattern silently, which is
        // how `global: Counter;` and a doubled `global: stdin_;` both went
        // unnoticed: the script looked like it published two things, `local: *` hid
        // the real symbol, and the `.so` came out short with no message. This turns
        // the next such disagreement into a link failure naming the symbol.
        //
        // It catches a name nothing answers to. It cannot catch a name answering to
        // the *wrong* symbol -- `stdin_` for a global whose symbol is `stdin__` --
        // because both exist; that one is closed by `published` coming from the
        // emitter, which is the same place the header's "C symbol:" comment does.
        command.arg("-Wl,--no-undefined-version");
    }
    // **Said out loud, because from the outside it looks like an export.** The
    // product's manifest promises "publishes what `./src/main.ts` exports" and
    // the header carries the name; only the symbol table disagrees, and nobody
    // reads that.
    //
    // Reported from here rather than beside the emission: a static archive does
    // keep a class's methods as symbols, so there the name is undeclared rather
    // than absent. It is this branch, where `local: *` is about to hide
    // everything unnamed, that turns "no declaration" into "not in the artifact".
    for name in &wrote.published_without_a_symbol {
        println!(
            "  `{name}` is exported but crosses no C symbol: \
             the header carries its layout, not a way to call it"
        );
    }
    Ok(())
}

/// The version node a shared library's exports are defined under: the file
/// name hosts record it by, the soname where one is given.
///
/// **An anonymous script leaves the exports unversioned, and an unversioned
/// definition answers anyone's reference** (#972). A library exporting `error`
/// lost its own calls to glibc's `error` when a host `dlopen`ed it, because
/// libc came first in the global scope; and linked into a host it took glibc's
/// place for every other object, since glibc's loader accepts an unversioned
/// definition for another object's `error@GLIBC_2.2.5`. Under a named node
/// the library's own references require `error@<node>`, which libc's
/// definition does not satisfy, and other objects' versioned references skip
/// the library's: both directions close, on either backend, measured with
/// ld.bfd and lld. The names hosts link against are unchanged.
///
/// **That is glibc's loader.** musl's ignores version names, and so does
/// bionic's before API 23: a library loaded there still binds its own call to
/// an export named like a libc function by scope order, where only the C
/// header lists rename the name, and they cover the headers the generated C
/// includes rather than everything libc defines.
///
/// Spelled in the characters `ld.bfd`'s script lexer accepts in a name:
/// `libacme-sdk.so` is a syntax error there (lld takes it). Every other
/// character becomes `_`. That is not injective, and need not be: a reference
/// records the file it binds to beside the version, so a node is only ever
/// compared within its own library.
fn version_node(artifact: &str) -> String {
    let mut node: String = artifact
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if !node.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        node.insert(0, '_');
    }
    node
}

/// A version script naming exactly what crosses the ABI, under `node`.
///
/// A library's surface takes its [`version_node`]. An entry point found only
/// by name (an addon's Node-API registration, an executable's `main`) has no
/// host linking against it, and stays anonymous.
fn version_script(node: Option<&str>, published: &[String]) -> String {
    let node = node.map_or_else(String::new, |node| format!("{node} "));
    // **An empty `global:` is a syntax error, not an empty set.** `ld` reads
    // `global:` immediately followed by `local:` as a malformed script and says
    // `syntax error in VERSION script` naming the `local:` line, which is not
    // where the problem is. A program whose every export lowering refused has
    // nothing to publish and still has to link.
    if published.is_empty() {
        return format!("{node}{{\n  local:\n    *;\n}};\n");
    }
    let mut text = format!("{node}{{\n  global:\n");
    for symbol in published {
        text.push_str("    ");
        text.push_str(symbol);
        text.push_str(";\n");
    }
    text.push_str("  local:\n    *;\n};\n");
    text
}

/// The products this run builds: one by name, or all of them.
fn chosen_products(
    resolved: &nts_build::config::Resolved,
) -> Result<Vec<(&str, &nts_build::config::Product)>> {
    let named = requested_product()?;
    Ok(match named.as_deref() {
        // One product by name, and `product` reports what a config declares when
        // the name is not one of them.
        Some(_) => nts_build::config::product(resolved, named.as_deref())?
            .into_iter()
            .collect(),
        // Every product. A config with several is the normal case -- a shared
        // library beside a static archive of the same code is two -- and
        // building all of them is what "build this project" means.
        None => resolved
            .products
            .iter()
            .map(|(k, v)| (k.as_str(), v))
            .collect(),
    })
}

/// Stop where a package this product depends on does not claim the target.
fn refuse_unclaimed_target(
    name: &str,
    config_roots: &[Utf8PathBuf],
    target: &nts_build::config::Target,
    tsconfig: &Utf8Path,
) -> Result<()> {
    let unsatisfied = unsatisfied_claims(config_roots, target, tsconfig);
    if unsatisfied.is_empty() {
        return Ok(());
    }
    bail!(
        "product `{name}` targets {} and {} package(s) it depends on do not claim it: \
         {}. A package's `targets` is what it says it supports, so either this product \
         is not for that platform or the package's claim is out of date",
        target.id,
        unsatisfied.len(),
        unsatisfied.join("; ")
    )
}

/// A package whose support claim does not cover the target being built.
///
/// **The check `tooling/config`'s own doc promised and nobody wrote.**
/// `Config.targets` is "a claim rather than a preference -- there is no
/// biometric prompt on a Linux server. A consumer whose target is outside this
/// set should fail at *configuration* time, naming the package and the target,
/// rather than at link time with a missing symbol." It was read in exactly one
/// place, to decide which bindings to generate for a package building itself.
///
/// `tests/workspace` is built around this: `biometrics` claims
/// `android-29` and `ios-17` only, `apps/linux` depends on it, and that is
/// described in the fixture as the constraint being *violated* there. Nothing
/// said so.
///
/// Compared with `claim_covers`, the same rule the native roots and the
/// manifests use -- a versioned claim is a floor -- so a package claiming
/// `android-29` covers an app compiling against `android-36` with a floor of 29
/// and does not cover one running back to 21.
fn unsatisfied_claims(
    config_roots: &[Utf8PathBuf],
    target: &nts_build::config::Target,
    tsconfig: &Utf8Path,
) -> Vec<String> {
    let own = nts_build::config::beside(tsconfig);
    let mut found = Vec::new();
    for config_path in config_roots {
        if own.as_ref() == Some(config_path) {
            continue;
        }
        let Ok(resolved) = nts_build::config::resolve(config_path) else {
            continue;
        };
        // No claim is a package that runs anywhere, which is most of them.
        let Some(claims) = resolved.targets.as_ref().filter(|it| !it.is_empty()) else {
            continue;
        };
        if claims.iter().any(|claim| {
            nts_build::config::claim_covers(claim, &target.id, target.minimum_version.as_deref())
        }) {
            continue;
        }
        let package = config_path.parent().unwrap_or_else(|| Utf8Path::new("."));
        found.push(format!("{package} claims {}", claims.join(", ")));
    }
    found.sort();
    found
}

/// The targets of a product this run should build.
///
/// **`--os` names the machine, because one product can declare several and a
/// machine can only build its own.** `apps/node-brownfield` fans an addon over
/// macOS, Linux and Windows; on a Linux box the macOS target is a refusal, and
/// that refusal is right -- but with no way to say which one you meant, the
/// correct refusal makes the whole product unbuildable everywhere.
///
/// A filter rather than skipping what cannot be built: silently dropping a
/// target reports success for an artifact that does not exist, and the count at
/// the end would be a true number about a smaller question.
fn targets_for<'a>(
    name: &str,
    product: &'a nts_build::config::Product,
    only_os: Option<&str>,
) -> Result<Vec<&'a nts_build::config::Target>> {
    let Some(os) = only_os else {
        return Ok(product.targets.iter().collect());
    };
    let wanted: Vec<&nts_build::config::Target> = product
        .targets
        .iter()
        .filter(|target| target.os == os)
        .collect();
    if wanted.is_empty() {
        let available: Vec<&str> = product.targets.iter().map(|t| t.os.as_str()).collect();
        bail!(
            "product `{name}` has no target for `--os {os}`. It declares: {}",
            available.join(", ")
        )
    }
    Ok(wanted)
}

/// Emit the build-system hooks a config's `integrate` names.
///
/// **A hook is an adapter, and it has to declare inputs and outputs.** Every
/// ecosystem has a "run this before compiling" step and every one of them is
/// different; what they share is that a host which is not told what the step
/// consumes and produces re-runs it on every build. `apps/node-brownfield` says
/// so about its own: "`prepare` runs on install, there is no input/output
/// declaration, so every install rebuilds" -- which is a property of npm rather
/// than of this, and is written down rather than papered over.
///
/// **Two are emitted and five are refused by name.** `cmake` and `npm` are the
/// two whose host is installed here, so they are the two whose output could be
/// *run* rather than merely written. Emitting an adapter nobody can execute is
/// how a generated file that does not work gets shipped -- this lane has
/// already found one of those in a `.so` this month -- so the rest say they are
/// not written rather than producing text that looks like an answer.
fn emit_integrations(
    resolved: &nts_build::config::Resolved,
    tsconfig: &Utf8Path,
    root: &Utf8Path,
) -> Result<()> {
    if resolved.integrate.is_empty() {
        return Ok(());
    }
    let project = tsconfig.parent().unwrap_or_else(|| Utf8Path::new("."));
    for hook in &resolved.integrate {
        let written = match hook.as_str() {
            "cmake" => write_cmake_hook(resolved, project, root)?,
            "npm" => write_npm_hook(project, root)?,
            // Unreachable: `refuse_unwritable_integrations` runs before the
            // emitter and stops on exactly this. Kept rather than made
            // `unreachable!()` so the two cannot drift into disagreeing about
            // which hooks exist.
            other => bail!("no adapter for `{other}`"),
        };
        println!("  hook: {written}");
    }
    Ok(())
}

/// Stop at a hook this cannot write, **before anything is emitted**.
///
/// `emit_integrations` runs after the products, because a hook names the
/// artifacts they produce. That is the wrong place to *refuse* from: with the
/// check there, `apps/windows-brownfield` cross-compiled a DLL and then failed
/// on its `msbuild` hook, which is a build that half-emitted and said so
/// afterwards -- the thing `refuse_unpackaged` exists to prevent one layer up.
///
/// Deciding is cheap and writing is not, so they separate cleanly.
fn refuse_unwritable_integrations(resolved: &nts_build::config::Resolved) -> Result<()> {
    for hook in &resolved.integrate {
        if matches!(hook.as_str(), "cmake" | "npm") {
            continue;
        }
        bail!(
            "this project's `integrate` names `{hook}`, and the adapter for it is not \
             written. Emitting one that nobody here can run is how a generated file \
             that does not work gets shipped -- `cmake` and `npm` are the two this \
             emits, and they are the two whose host is here to run them. Remove it \
             from `integrate`, or invoke `nts build` from your {hook} build directly"
        )
    }
    Ok(())
}

/// An absolute, normalised path, for a file a *different* build system reads.
///
/// **Measured, not predicted.** The first `CMake` hook wrote the paths as this
/// build saw them -- `tests/workspace/apps/linux-brownfield/./nts/sdk.ts` --
/// and `CMake` resolves a relative path against its own build directory. It
/// *configured* cleanly and failed at build with `No rule to make target`,
/// which is the exact shape of an adapter that was written and never run.
///
/// `canonicalize` also removes the `./` a joined `entry` leaves behind.
fn absolute(path: &Utf8Path) -> Utf8PathBuf {
    // **The empty path is the current directory, not nothing.** `nts build
    // tsconfig.json` gives a parent of `""`, `canonicalize("")` fails, and the
    // fallback wrote an empty project into the hook -- so `CMake` ran `nts build
    // --out ...` with no project, in its own build directory, and got "no
    // `tsconfig.json` here". Found by running the test with a relative path,
    // which is the only reason it was reachable at all.
    let path = if path.as_str().is_empty() {
        Utf8Path::new(".")
    } else {
        path
    };
    std::fs::canonicalize(path)
        .ok()
        .and_then(|p| Utf8PathBuf::from_path_buf(p).ok())
        .unwrap_or_else(|| path.to_owned())
}

/// A `CMake` config package, so a consumer writes `find_package` and not a path.
///
/// `apps/linux-brownfield` states the shape: "an `add_custom_command` plus a
/// generated `CMake` config package, so a consumer writes `find_package(Acme)`
/// rather than a path". Both halves matter -- the imported target is what a
/// consumer links, and the custom command is what makes their build re-run ours
/// when a source changes instead of once at configure time.
///
/// **`DEPENDS` on the TypeScript, `OUTPUT` on the artifact**, which is the
/// input/output declaration the adapter exists to carry. Without it `CMake` has
/// no reason to re-run anything and a consumer's incremental build silently
/// compiles stale TypeScript.
fn write_cmake_hook(
    resolved: &nts_build::config::Resolved,
    project: &Utf8Path,
    root: &Utf8Path,
) -> Result<Utf8PathBuf> {
    let project = absolute(project);
    let root = absolute(root);
    let mut text = String::from(
        "# Generated by nts. Include this from your CMakeLists.txt:\n\
         #     include(${CMAKE_CURRENT_LIST_DIR}/nts.cmake)\n\
         # then link the targets it defines.\n\
         #\n\
         # Regenerated by `nts build`; edit the nts.config.ts instead.\n\n\
         find_program(NTS_EXECUTABLE nts REQUIRED)\n\n",
    );
    // **One rule per (product, target), not per product.** Taking
    // `targets.first()` names one artifact for a product that declares
    // several, so a consumer linking the second one would find a rule that
    // never builds it -- and `CMake` would report the missing file rather than
    // the missing rule. `apps/node-brownfield` declares four machines for one
    // addon, which is the ordinary case rather than the exotic one.
    for (name, product) in &resolved.products {
        for target in &product.targets {
            let artifact = root
                .join(name)
                .join(target_directory(target))
                .join(artifact_name(name, product, target));
            // **The plain name where it is unambiguous.** `apps/linux-brownfield`
            // asks for a consumer writing `find_package(Acme)` rather than a path,
            // and `nts::sdk_linux_gnu_x86_64` is a path with underscores. A product
            // with one target gets `nts::sdk`; one with several has to say which,
            // because two targets cannot both answer to one name.
            let label = if product.targets.len() == 1 {
                name.clone()
            } else {
                format!(
                    "{name}_{}",
                    target_directory(target).replace(['-', '.'], "_")
                )
            };
            let entry = absolute(&project.join(&product.entry));
            let kind = match product.kind.as_str() {
                "static-library" => "STATIC",
                _ => "SHARED",
            };
            // `IMPORTED GLOBAL` so a consumer can link it from any directory, and
            // the custom target is what carries the dependency: an imported target
            // cannot itself have a build rule.
            let _ = write!(
                text,
                "# --- {name} for {} ---\n\
             add_custom_command(\n\
             \x20 OUTPUT {artifact}\n\
             \x20 COMMAND ${{NTS_EXECUTABLE}} build {project} --out {root}\n\
             \x20 DEPENDS {entry}\n\
             \x20 COMMENT \"nts: building {name}\"\n\
             \x20 VERBATIM)\n\
             add_custom_target(nts_{label}_build DEPENDS {artifact})\n\
             add_library(nts::{label} {kind} IMPORTED GLOBAL)\n\
             set_target_properties(nts::{label} PROPERTIES IMPORTED_LOCATION {artifact})\n\
             add_dependencies(nts::{label} nts_{label}_build)\n\n",
                target.id
            );
        }
    }
    let path = root.join("nts.cmake");
    std::fs::create_dir_all(&root).with_context(|| format!("creating {root}"))?;
    std::fs::write(&path, text).with_context(|| format!("writing {path}"))?;
    Ok(path)
}

/// An npm lifecycle script, and the line to add to `package.json`.
///
/// **The weakest of the seven, and the fixture says so**: `prepare` runs on
/// install and npm has nowhere to declare inputs and outputs, so every install
/// rebuilds. That is a property of npm rather than of this, and writing it into
/// the generated file is better than a consumer discovering it.
fn write_npm_hook(project: &Utf8Path, root: &Utf8Path) -> Result<Utf8PathBuf> {
    // Absolute for the same reason `CMake`'s are: npm runs `prepare` with the
    // package root as the cwd, which is not where this build was invoked from.
    let project = absolute(project);
    let root = absolute(root);
    let path = root.join("nts-prepare.mjs");
    std::fs::create_dir_all(&root).with_context(|| format!("creating {root}"))?;
    std::fs::write(
        &path,
        format!(
            "// Generated by nts. Add to package.json:\n\
             //     \"scripts\": {{ \"prepare\": \"node {path}\" }}\n\
             //\n\
             // npm has nowhere to declare what this consumes or produces, so it runs\n\
             // on every install rather than when a source changed. That is npm's\n\
             // limitation and not one this can fix from here.\n\
             import {{ spawnSync }} from \"node:child_process\";\n\
             const nts = process.env.NTS_BIN ?? \"nts\";\n\
             // `prepare` runs on the machine installing the package, and a\n\
             // node addon is declared for several. node spells two of them its\n\
             // own way, so this is where that vocabulary is translated -- once,\n\
             // at the boundary where it arrives.\n\
             const here = {{ darwin: \"macos\", win32: \"windows\" }}[process.platform]\n\
             \x20 ?? process.platform;\n\
             const done = spawnSync(\n\
             \x20 nts,\n\
             \x20 [\"build\", {project:?}, \"--out\", {root:?}, \"--os\", here],\n\
             \x20 {{ stdio: \"inherit\" }},\n\
             );\n\
             if (done.error) {{\n\
             \x20 console.error(`nts: could not run ${{nts}} -- is it on PATH?`);\n\
             \x20 process.exit(1);\n\
             }}\n\
             process.exit(done.status ?? 1);\n"
        ),
    )
    .with_context(|| format!("writing {path}"))?;
    Ok(path)
}

/// Where one target's output goes, under a product's directory.
///
/// The id and the architecture, because the id alone does not separate them: a
/// Node addon for darwin-arm64 and one for linux-x64 share `node-api-8`, which
/// is the point of that id and exactly why it cannot be the directory name.
fn target_directory(target: &nts_build::config::Target) -> String {
    match &target.arch {
        Some(arch) => format!("{}-{arch}", target.id),
        None => target.id.clone(),
    }
}

/// What one emitter invocation has been told to produce.
///
/// **The product is passed, not re-derived.** `nts build` iterates a config's
/// products and calls an emitter for each; if the emitter then resolved the
/// config again and picked by `--product`, it would pick a *different* one --
/// or refuse as ambiguous -- while the loop thought it had said which. Two
/// answers to "which product", one of them wrong, in the same process.
///
/// `None` is a bare `emit-*`, which has no product and asks the config itself.
#[derive(Clone, Copy)]
struct Emission<'a> {
    shape: Shape,
    /// The product and the name it is declared under, when a build chose it.
    product: Option<(&'a str, &'a nts_build::config::Product)>,
    /// Whether the caller goes on to compile and link what is written.
    ///
    /// `emit-c --out` ends by printing the `cc` command a person now has to
    /// run, which is right for `emit-c` and is noise from `nts build` -- it
    /// prints a command it has already run, and a reader who pastes it gets a
    /// second, differently-flagged copy of the artifact they already have.
    linking: bool,
    /// Only a build may opt into shipping the program after diagnosed cuts.
    allow_partial: bool,
    /// The event loop the program runs under: `host:loop`, resolved under the
    /// target's provider profile (`providers::event_loop`). `None` where the
    /// profile provides no loop of nts's -- Chromium's renderer and a Node
    /// addon's host run their own -- so no callback is a checkpoint and no
    /// standalone entry point can be written.
    ///
    /// A GTK program runs `g_application_run` from inside module evaluation,
    /// and that loop -- not libuv's -- is what turns until it quits: the gtk
    /// target's profile pins `GLib`'s. On macOS the macos profile pins the
    /// main `CFRunLoop`; a program that reaches no Apple framework cannot
    /// start it, so its adapter glue is pruned and libuv's own loop runs
    /// (`LoopHost::for_program`).
    host: Option<nts_codegen_c::LoopHost>,
    /// The target's C ABI, which decides a `long`'s width and every native
    /// size and offset the backend emits. HIR does not know it.
    abi: nts_core::hir::native::NativeAbi,
    /// The program rendered by the LLVM backend for this platform, in place of
    /// `program.c`. Everything else the C emission writes -- the runtime, the
    /// entry point, the loop host -- is the same files either way.
    llvm: Option<nts_codegen_llvm::Platform>,
    /// Whether the LLVM module is emitted for a counting build
    /// (`nts emit-llvm --count-operations`, which only `tooling/memory`
    /// asks for). C needs no flag: its program counts under the same
    /// `NTS_COUNT_OPERATIONS` its runtime is compiled with.
    counting: nts_codegen_common::release::Counting,
    /// An emitted program and matching runtime built to count allocations.
    census: bool,
}

impl Emission<'_> {
    /// Only a static product selects a source namespace. Bare emissions and
    /// other products keep the ABI their consumers already use.
    fn source_symbols<'p>(
        &self,
        program: &'p hir::Program,
    ) -> Result<nts_codegen_common::source_symbols::SourceSymbols<'p>> {
        match self.product {
            Some((name, product)) if product.kind == "static-library" => {
                nts_codegen_common::source_symbols::SourceSymbols::for_product(
                    program,
                    name,
                    product.prefix.as_deref(),
                )
                .map_err(anyhow::Error::msg)
                .with_context(|| format!("product `{name}`"))
            }
            _ => Ok(nts_codegen_common::source_symbols::SourceSymbols::new(
                program,
            )),
        }
    }

    /// The C data models the program is checked against: a value stored into
    /// a written scalar kind must fit it on every one (`docs/records/notebooks/scalar-numbers.md`,
    /// S6). The product's targets, all of them -- each target's build checks
    /// the same program, so one that fits Linux's `long` and not Windows'
    /// fails for both -- or, with no product, the one this emits for.
    fn scalar_targets(&self) -> nts_core::hir::native::Targets {
        match self.product {
            Some((_, product)) => product_abis(product),
            None => nts_core::hir::native::Targets::only(self.abi),
        }
    }

    /// Whether a callback returning to this emission's loop is a checkpoint
    /// (`hir::Options::callbacks_checkpoint`): the native backends under a
    /// loop host that checkpoints after callbacks. One answer for every
    /// preparation of the emission, so `hir --prepared` shows the program the
    /// emitters receive -- a GTK program's suspending bridges included.
    fn callbacks_checkpoint(&self, backend: nts_codegen_common::Backend) -> bool {
        matches!(
            backend,
            nts_codegen_common::Backend::C | nts_codegen_common::Backend::Llvm
        ) && self
            .host
            .is_some_and(nts_codegen_c::LoopHost::checkpoints_after_callbacks)
    }

    /// The LLVM module that takes `program.c`'s place, when this emission
    /// renders one: for its platform, and for a counting build when asked.
    fn llvm_module<'p>(
        &self,
        program: &'p hir::Program,
        symbols: &std::rc::Rc<nts_codegen_common::source_symbols::SourceSymbols<'p>>,
        census: Option<&'p hir::memory::EmissionSites>,
    ) -> Option<nts_codegen_llvm::Emitted> {
        self.llvm.map(|platform| {
            nts_codegen_llvm::emit_for_census(
                program,
                platform,
                std::rc::Rc::clone(symbols),
                self.counting,
                census,
            )
        })
    }

    /// A bare `emit-*`: the flags are all it has to go on. Its loop waits
    /// for the backend and OS it emits for ([`Self::for_backend`]).
    fn from_flags() -> Self {
        Self {
            shape: Shape::from_flags(),
            product: None,
            linking: false,
            allow_partial: false,
            host: None,
            // No target was named, so the program is for this machine.
            abi: native_abi(host_os(), host_arch()),
            llvm: None,
            counting: nts_codegen_common::release::Counting::Off,
            census: false,
        }
    }

    /// A bare emission for `backend` on `os`: its loop resolved under
    /// `--profile` (`providers::bare_loop`).
    ///
    /// # Errors
    /// A `--profile` that names no profile, or whose loop does not run there,
    /// or, for an executable (`--main`), whose loop is the host's: a
    /// standalone program demands one, before anything is written.
    fn for_backend(self, backend: &str, os: &str) -> Result<Self> {
        Ok(Self {
            host: providers::bare_loop(backend, os, self.shape == Shape::Executable)?,
            ..self
        })
    }
}

/// The name a `--product` flag selects, when a config declares more than one.
fn requested_product() -> Result<Option<String>> {
    let args: Vec<String> = std::env::args().collect();
    let Some(at) = args.iter().position(|arg| arg == "--product") else {
        return Ok(None);
    };
    // **A flag with no value is a mistake, not a default.** `--product` at the
    // end of the line selected nothing and the build quietly did every product,
    // which is the shape this lane keeps finding: a flag that parses, does
    // nothing, and reports success.
    match args.get(at + 1) {
        Some(name) if !name.starts_with("--") => Ok(Some(name.clone())),
        _ => bail!("`--product` needs the name of a product to build"),
    }
}

/// The reachability roots this invocation names, or `None` for every export.
///
/// Three sources, in this order, and the order is the claim:
///
/// 1. **`--entry`**, which names roots outright.
/// 2. **`--main`**, which says the product is an executable -- so a module's
///    exports are not roots, because nothing outside the program can call them,
///    and the entry is module evaluation, because that is what an executable is.
/// 3. **`exports:` in `nts.config.ts`**, which is the same claim written down
///    once instead of passed on every invocation.
///
/// `None` is `Roots::EveryExport`, which is what a library with no narrowing is:
/// every export is a root and every root's signature is its published ABI.
///
/// These are names, not a product: whether they close the program is the
/// shape's answer (`emission::product_roots`). An executable's are
/// `Roots::Entry`; an addon's or a library's are `Roots::Declared`, because its
/// host calls them and whatever they hand back.
///
/// A flag beats the file because a flag is what you type to answer a question
/// about this run. The file is not a default the flag overrides so much as the
/// same statement made durably, and where both are present the transient one is
/// the one that was meant.
fn selected_roots(shape: Shape) -> Option<Vec<String>> {
    let named = entry_names();
    let mut roots = match (named.is_empty(), shape == Shape::Executable) {
        (false, _) => named,
        (true, true) => Vec::new(),
        // Nothing on the command line names roots. A configured product may
        // still narrow the surface, which `configured_surface` answers.
        (true, false) => return None,
    };
    // Module evaluation is a root in the same sense a named entry is: nothing
    // *calls* it, and the program is wrong without it. The no-`--entry` arm has
    // always known that; the named arm dropped it, and `nts-bench` had to push
    // it back with a comment saying why.
    //
    // It surfaces as a wrong **answer** rather than a link error, which is what
    // makes it worth fixing rather than documenting. The JVM lane found
    // `symbol-keyed-map --entry work` printing 32768 against node's 10240: five
    // module-level `const` symbols stayed null, five distinct map keys collapsed
    // into one, and every lookup hit it. 24 of the 60 bench cases have a
    // `module#init`.
    //
    // Worse, their sweep reported `agree` for two days -- `java` and `dalvikvm`
    // were bit-identical on a program that was not the benchmark. Two runtimes
    // agreeing is what a wrong program does too.
    if !roots.iter().any(|name| name == hir::lower::MODULE_INIT) {
        roots.push(hir::lower::MODULE_INIT.to_owned());
    }
    Some(roots)
}

/// The product this build is for, if a config beside the tsconfig declares one.
///
/// **Absent at every step is not an error.** Most projects have no config and a
/// config need not declare products -- both mean "nothing here says what is
/// being built", which is the case `Roots::EveryExport` is the safe answer to.
/// What *is* an error is a config that exists and cannot be read, or one with
/// several products and no `--product` to choose between them: emitting an
/// artifact nobody asked for, under a name that says otherwise, is worse than
/// stopping.
fn configured_product(tsconfig: &Utf8Path) -> Result<Option<(String, nts_build::config::Product)>> {
    let Some(path) = nts_build::config::beside(tsconfig) else {
        return Ok(None);
    };
    let resolved = nts_build::config::resolve(&path)?;
    let named = requested_product()?;
    let Some((name, product)) = nts_build::config::product(&resolved, named.as_deref())? else {
        return Ok(None);
    };
    Ok(Some((name.to_owned(), product.clone())))
}

/// What a configured product contributes to lowering: its entry file, and the
/// fact that its surface is that entry's.
///
/// **This is what `exports: [...]` used to do, without the list.** That field
/// was a hand-written set of the names crossing the ABI, and it was a second
/// statement of what the entry module already exports. It only had a question
/// to answer because the default root set is `EveryExport`, which is wider than
/// any artifact this compiler emits: a helper exported so a sibling module can
/// import it stayed a root, and getting it out needed a list. Naming the entry
/// -- which a product must do anyway, to be built at all -- says the same thing
/// and cannot disagree with the source.
///
/// A `--main` or `--entry` on the command line has already won by the time this
/// is asked; it returns `None` for an executable, whose roots are its entry
/// points rather than a published surface.
fn configured_surface(
    tsconfig: &Utf8Path,
    snapshot: &nts_semantic_schema::SemanticSnapshot,
    emission: Emission,
) -> Result<Option<Vec<String>>> {
    configured_surface_to(tsconfig, snapshot, emission, &mut EmissionReport::live())
}

fn configured_surface_to(
    tsconfig: &Utf8Path,
    snapshot: &nts_semantic_schema::SemanticSnapshot,
    emission: Emission,
    report: &mut EmissionReport,
) -> Result<Option<Vec<String>>> {
    if !entry_names().is_empty() || emission.shape == Shape::Executable {
        return Ok(None);
    }
    // Told, or asked. `nts build` has already chosen; a bare `emit-*` has not.
    let chosen = match emission.product {
        Some((name, product)) => Some((name.to_owned(), product.clone())),
        None => configured_product(tsconfig)?,
    };
    let Some((name, product)) = chosen else {
        return Ok(None);
    };
    let directory = tsconfig.parent().unwrap_or_else(|| Utf8Path::new("."));
    let entry = directory.join(&product.entry);
    let matched = nts_frontend_ts::entry_uris_for(std::slice::from_ref(&entry), snapshot);
    if matched.is_empty() {
        bail!(
            "product `{name}` names `{}` as its entry and no source in this program is \
             that file. The tsconfig decides what the program contains; this decides which \
             of it is the product's surface, so the two have to agree",
            product.entry
        );
    }
    // Said out loud, because it changes what is emitted and was not asked for on
    // this command line. A narrowed surface that happens silently is
    // indistinguishable from a compiler that lost the function.
    report.err(format_args!(
        "{}: product `{name}` publishes what `{}` exports",
        FILE_LABEL, product.entry
    ));
    Ok(Some(matched))
}

/// What the notice above calls the config, without re-deriving the path.
const FILE_LABEL: &str = nts_build::config::FILE_NAME;

/// Index contracts from the declarations the checker resolved, never from an
/// external positional file. JVM descriptor parsing belongs to the JVM layer.
fn foreign_tables(
    snapshot: &nts_semantic_schema::SemanticSnapshot,
) -> Result<hir::runtime::ForeignTable> {
    let mut out = rustc_hash::FxHashMap::default();
    for node in &snapshot.nodes {
        let Some(attributes) = node.native.as_ref().and_then(|native| native.jvm.as_ref()) else {
            continue;
        };
        let at = node.origin.location;
        let source = &snapshot.sources[at.file.0 as usize];
        let binding = nts_jvm_emitter::bind::read_binding(attributes).map_err(|why| {
            anyhow!(
                "{}:{}: @ntsJvm `{}`: {why}",
                source.display_path,
                at.span.start,
                attributes.binding
            )
        })?;
        let kind = match binding.call {
            nts_jvm_emitter::bind::Call::Static => hir::runtime::ForeignKind::Static,
            nts_jvm_emitter::bind::Call::Virtual => hir::runtime::ForeignKind::Virtual,
            nts_jvm_emitter::bind::Call::Interface => hir::runtime::ForeignKind::Interface,
            nts_jvm_emitter::bind::Call::Special => hir::runtime::ForeignKind::Special,
            nts_jvm_emitter::bind::Call::Field => hir::runtime::ForeignKind::Field,
            nts_jvm_emitter::bind::Call::StaticField => hir::runtime::ForeignKind::StaticField,
        };
        out.insert(
            (at.file.0, at.span.end),
            hir::runtime::ForeignCall {
                key: binding.key,
                kind,
            },
        );
    }
    Ok(out)
}

/// The memory provider this invocation selected.
///
/// **One answer, because two disagreeing is the failure it prevents.** `emit_c`
/// read `--rc` itself to decide whether to print the `-DNTS_PROVIDER_RC` note,
/// and preparation read it to pick the provider. The note exists because
/// compiling the runtime without that define while the program counts references
/// balances every count and still grows the heap -- so a version of this where
/// the two reads drifted would print the wrong advice about the quiet failure it
/// was written to prevent.
/// Whether the command line asked for reference counting by name.
///
/// What a host-GC backend refuses (`provider::host_gc`): the JVM
/// manage memory through their host, and a `--rc` asked of them is a mistake
/// worth a sentence. `nts build` counting on native by default is not a
/// request, and a JVM or Android product built by it is no such mistake.
fn rc_requested() -> bool {
    std::env::args().any(|arg| arg == "--rc")
}

fn selected_provider() -> hir::Memory {
    // **What ships counts references.** NoGC never frees: a testing provider,
    // never a shipped one (the user, 2026-10-22). So `nts build`, which makes
    // what ships, counts unless told `--nogc`; the testing and inspection
    // commands (`check`, `emit-c`, `hir`, ...) keep NoGC unless told `--rc`.
    let args: Vec<String> = std::env::args().collect();
    let shipping = args.get(1).is_some_and(|command| command == "build");
    let counted = args.iter().any(|arg| arg == "--rc")
        || (shipping && !args.iter().any(|arg| arg == "--nogc"));
    if counted {
        hir::Memory::ReferenceCounting
    } else {
        hir::Memory::NoGc
    }
}

fn emit_llvm(
    tsconfig: &Utf8Path,
    emission: Emission,
    platform: nts_codegen_llvm::Platform,
) -> Result<()> {
    let _costs = nts_differential::case_costs::session(tsconfig);
    let mut report = EmissionReport::live();
    let input = EmissionInput::open(tsconfig, emission, &mut report)?;
    let (prepared, metadata) =
        input.prepare(emission, nts_codegen_common::Backend::Llvm, &mut report)?;
    emit_llvm_prepared(
        &prepared,
        &metadata.sources,
        (platform, emission.counting),
        &mut report,
    );
    Ok(())
}

fn emit_llvm_prepared(
    prepared: &hir::Prepared,
    sources: &[nts_diagnostics::SourceFile],
    (platform, counting): (
        nts_codegen_llvm::Platform,
        nts_codegen_common::release::Counting,
    ),
    report: &mut EmissionReport,
) {
    let _emission = nts_differential::case_costs::span("llvm.emit");
    let mut locations = SourceLocations::new(sources);
    for diagnostic in &prepared.diagnostics {
        report.err(format_args!("{}", locations.diagnostic_line(diagnostic)));
    }
    let emitted = nts_codegen_llvm::emit_with_source_symbols(
        &prepared.program,
        platform,
        std::rc::Rc::new(nts_codegen_common::source_symbols::SourceSymbols::new(
            &prepared.program,
        )),
        counting,
    );
    for diagnostic in &emitted.diagnostics {
        report.err(format_args!(
            "  declined: {} {}",
            diagnostic.code, diagnostic.message
        ));
    }
    report.text(format_args!("{}", emitted.text));
}

#[derive(Debug)]
struct JvmWrote {
    initializes: bool,
    omissions: build_manifest::Refusals,
}

/// `nts emit-jvm <tsconfig> [--out <dir>] [--text]` — the same program, as
/// class files.
///
/// `--out` writes the classes *and* the runtime jar, which is what it takes to
/// run anything: `java -cp <dir>:<dir>/nts-runtime.jar nts.gen.Program`.
/// Without it nothing is written, because a class file is bytes and printing
/// them to a terminal helps nobody -- `--text` is what to read instead.
/// Records whether the program has module evaluation to run, which is what an
/// executable's launcher calls. Derived the same way `write_standalone` derives
/// it for the C lane, so the two cannot disagree about what an entry point is.
fn emit_jvm(
    tsconfig: &Utf8Path,
    out: Option<&Utf8Path>,
    text: bool,
    emission: Emission,
) -> Result<JvmWrote> {
    let _costs = nts_differential::case_costs::session(tsconfig);
    nts_codegen_common::provider::host_gc("jvm", rc_requested()).map_err(anyhow::Error::msg)?;
    let mut report = EmissionReport::live();
    let input = EmissionInput::open(tsconfig, emission, &mut report)?;
    let (prepared, metadata) =
        input.prepare(emission, nts_codegen_common::Backend::Jvm, &mut report)?;
    emit_jvm_prepared(
        &prepared,
        &metadata.sources,
        out,
        text,
        emission,
        &mut report,
    )
}

fn emit_jvm_prepared(
    prepared: &hir::Prepared,
    sources: &[nts_diagnostics::SourceFile],
    out: Option<&Utf8Path>,
    text: bool,
    emission: Emission,
    report: &mut EmissionReport,
) -> Result<JvmWrote> {
    let _emission = nts_differential::case_costs::span("jvm.emit");
    let mismatches = nts_codegen_common::provider::host_gc_diagnostics(&prepared.program, "jvm");
    let mut locations = SourceLocations::new(sources);
    for diagnostic in &mismatches {
        report.err(format_args!("{}", locations.diagnostic_line(diagnostic)));
    }
    if !mismatches.is_empty() {
        bail!(
            "jvm HostGc preparation declined {} counting marker(s)",
            mismatches.len()
        );
    }

    for diagnostic in &prepared.diagnostics {
        report.err(format_args!("{}", locations.diagnostic_line(diagnostic)));
    }
    // **The package the product declares, as a binary-name prefix.** A config
    // says `com.acme.sdk` because that is how Java spells a package; the class
    // file wants `com/acme/sdk`, and this is the one place the two meet.
    let package = emission
        .product
        .and_then(|(_, product)| product.java_package.as_deref())
        .map_or_else(
            || nts_codegen_jvm::DEFAULT_PACKAGE.to_owned(),
            |named| named.replace('.', "/"),
        );
    let emitted = nts_codegen_jvm::emit_into(&package, &prepared.program);
    for diagnostic in &emitted.diagnostics {
        report.err(format_args!(
            "  declined: {} {}",
            diagnostic.code, diagnostic.message
        ));
    }
    let mut omissions = build_manifest::Refusals::default();
    if emission.product.is_some() {
        omissions = build_manifest::Refusals::prepared(prepared, sources);
        omissions.diagnostics("jvm backend", &emitted.diagnostics, sources);
        omissions.require_complete(emission.allow_partial)?;
    }
    if text {
        for class in &emitted.classes {
            report.out(format_args!("class {}", class.binary_name));
            for method in &class.lines {
                report.out(format_args!("  {}{}", method.name, method.descriptor));
            }
        }
    }
    if let Some(out) = out {
        for class in &emitted.classes {
            let path = out.join(class.path());
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&path, &class.bytes)?;
        }
        // The runtime less the classes this program never names, and the
        // notices what it ships carries, as a C program's output does: a
        // reused output must not keep a notice for tables it no longer ships.
        let runtime = nts_codegen_jvm::program_runtime(&emitted);
        std::fs::write(out.join(nts_codegen_jvm::RUNTIME_JAR_NAME), &runtime.jar)?;
        let notices = out.join("notices");
        if notices.exists() {
            std::fs::remove_dir_all(&notices)?;
        }
        for (path, text) in runtime.notices {
            let path = out.join(path);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&path, text)?;
        }
        report.out(format_args!(
            "wrote {} class(es) and the runtime to {out}",
            emitted.classes.len()
        ));
    }
    let mut initializes = prepared
        .program
        .funcs
        .iter()
        .any(|func| func.name == hir::lower::MODULE_INIT);
    if emission.product.is_some() && emission.allow_partial {
        initializes = emitted.classes.iter().any(|class| {
            class
                .lines
                .iter()
                .any(|method| method.name == nts_codegen_jvm::module_init_method())
        });
    }
    Ok(JvmWrote {
        initializes,
        omissions,
    })
}

/// The refusals from the emitter that make its output unusable.
///
/// The two are not the same kind of thing and used to share an exit code.
/// Lowering *drops* the function it refuses, so its output is consistent -- a
/// smaller program, which is the right behaviour for a surface still growing,
/// and `emit-c` exits 0 for it deliberately.
///
/// The emitter cannot drop anything: by then the body is written. So a program
/// declaring one C symbol two ways got `NTS2007 foreign symbol `collide` has
/// conflicting ABI declarations`, exit 0, and a `program.c` that **compiles** --
/// with both functions in it and one of them calling through the other's
/// prototype. Every `build.sh` here runs `set -e` against that exit code.
///
/// **Not every emitter diagnostic**, and the first version of this made that
/// mistake. Most of them are declines -- a type with no layout, which the node
/// profile reports 199 of -- and the program that remains is the one the tree
/// builds. Treating those as fatal turned sixteen node modules from building
/// into regressed. `nts_codegen_c::leaves_the_program_inconsistent` draws the
/// line, where the diagnostics are raised.
fn refuse_if_the_emitter_declined(diagnostics: &[nts_diagnostics::Diagnostic]) -> Result<()> {
    let fatal = diagnostics
        .iter()
        .filter(|d| nts_codegen_c::leaves_the_program_inconsistent(d))
        .count();
    if fatal == 0 {
        return Ok(());
    }
    bail!(
        "{fatal} emitter refusal(s) leave the C above inconsistent: it is not a \
         program to build. Unlike a lowering refusal, which drops the function it \
         names, these leave it in with something else's ABI"
    )
}

/// What a C emission produced, for whoever has to compile it.
///
/// **Returned rather than re-derived.** A build has to know which `.c` files to
/// compile and which symbols the artifact publishes, and both are decided here:
/// `support_files` is already "the one list, so that the several places which
/// build a program agree about it", and the published names are
/// `program.public_api`. The alternative is a linker script built by parsing
/// `program.h`, which is a second reading of something this function had in
/// hand.
#[derive(Debug, Default)]
struct Wrote {
    /// Translation units to compile, relative to the output directory.
    sources: Vec<String>,
    /// C symbols the artifact publishes.
    published: Vec<String>,
    /// Whether the program sends an Objective-C message (`-lobjc`), and the
    /// frameworks its bindings name (one `-framework` each), at the link.
    objc: bool,
    frameworks: Vec<String>,
    /// Whether the program activates a Windows App SDK class (`Microsoft.*`),
    /// and so ships the SDK's bootstrapper beside itself.
    winappsdk: bool,
    /// The C libraries its bindings name (`@ntsLibrary`), one `-l` each.
    libraries: Vec<String>,
    /// Whether the program has module-level code to evaluate.
    ///
    /// **A program that is only declarations has nothing to evaluate**, so
    /// `module__init` is never emitted and referencing it is a link error --
    /// which `write_standalone` has always known and passes to
    /// `standalone_main`. The library initialiser needs the same fact, and
    /// found out by `--no-undefined` catching `undefined reference to
    /// module__init` on a fixture whose only function was refused.
    initializes: bool,
    /// The frozen C symbol called by the load-time constructor.
    initializer: String,
    /// Published API names that cross no C symbol, so nothing outside can reach
    /// them.
    ///
    /// **A build that publishes nothing for an export must say so.** An
    /// exported *class* is the whole of this set today: `program.h` emits its
    /// layout and its `_Static_assert`s and declares not one function, because
    /// its methods take `NtsObj_X *` -- a pointer to a struct the boundary hands
    /// out the definition of but no way to obtain. Before this field the name
    /// went into the linker version script as though it were a symbol, where it
    /// matched nothing and read, from the outside, exactly like an export.
    published_without_a_symbol: Vec<String>,
    /// Functions lowering refused, which are absent from the artifact.
    ///
    /// **Counted because a build that drops functions must say so.** `emit-c`
    /// prints each refusal to stderr and exits zero on purpose -- most are
    /// declines, and "the program that remains is the one the tree builds",
    /// which twenty-four node modules depend on. But a build whose last line is
    /// `1 artifact(s)` has told the reader the opposite of what happened. A
    /// probe here emitted an executable whose only statement was refused: it
    /// compiled, linked, ran, exited zero and did nothing.
    refused: usize,
    omissions: build_manifest::Refusals,
}

#[derive(Clone, Copy)]
struct NativeOutput<'a> {
    refused: usize,
    initializes: bool,
    addon: Option<&'a nts_codegen_napi::Addon>,
}

impl Wrote {
    /// Whether the program is an Apple one: it sends messages or links a
    /// framework, so it needs Apple's linker and libraries.
    fn uses_apple(&self) -> bool {
        self.objc || !self.frameworks.is_empty()
    }
}

fn emit_c(tsconfig: &Utf8Path, out: Option<&Utf8Path>, emission: Emission) -> Result<Wrote> {
    if emission.census {
        anyhow::ensure!(
            out.is_some() && rc_requested(),
            "--memory-census requires --out and --rc"
        );
        anyhow::ensure!(
            emission.shape != Shape::Addon,
            "--memory-census requires a standalone native runtime"
        );
    }
    let _costs = nts_differential::case_costs::session(tsconfig);
    let mut report = EmissionReport::live();
    let input = EmissionInput::open(tsconfig, emission, &mut report)?;
    emit_c_opened(input, out, emission, &mut report)
}

/// An opened program, prepared for `emission`'s backend and written.
fn emit_c_opened(
    input: EmissionInput,
    out: Option<&Utf8Path>,
    emission: Emission,
    report: &mut EmissionReport,
) -> Result<Wrote> {
    let backend = if emission.llvm.is_some() {
        nts_codegen_common::Backend::Llvm
    } else {
        nts_codegen_common::Backend::C
    };
    let (prepared, metadata) = input.prepare(emission, backend, report)?;
    emit_c_prepared(prepared, &metadata.sources, out, emission, report)
}

fn emit_c_prepared(
    prepared: hir::Prepared,
    sources: &[nts_diagnostics::SourceFile],
    out: Option<&Utf8Path>,
    emission: Emission,
    report: &mut EmissionReport,
) -> Result<Wrote> {
    let _emission = nts_differential::case_costs::span("c.emit");
    let mut locations = SourceLocations::new(sources);
    for diagnostic in &prepared.diagnostics {
        report.err(format_args!("{}", locations.diagnostic_line(diagnostic)));
    }
    let mut omissions = if emission.product.is_some() {
        build_manifest::Refusals::prepared(&prepared, sources)
    } else {
        build_manifest::Refusals::default()
    };
    let program = prepared.program;
    let census = native_census_sites(&program, prepared.memory_sites.as_ref())?;
    let program = &program;
    let symbols = std::rc::Rc::new(emission.source_symbols(program)?);
    let plan = nts_codegen_c::EntryAbi::with_source_symbols(program, std::rc::Rc::clone(&symbols));
    let c_census = census.filter(|_| emission.llvm.is_none());
    let emitted = nts_codegen_c::emit::emit_planned_for_census(&plan, emission.abi, c_census);
    for diagnostic in &emitted.diagnostics {
        report.err(format_args!("{}", locations.diagnostic_line(diagnostic)));
    }
    if emission.product.is_some() {
        omissions.diagnostics("c backend", &emitted.diagnostics, sources);
        for name in &emitted.refused {
            omissions.named("c backend", name, "the backend did not emit this function");
        }
    }
    let rendered = out.and_then(|_| emission.llvm_module(program, &symbols, census));
    if let Some(rendered) = &rendered
        && emission.product.is_some()
    {
        omissions.diagnostics("llvm backend", &rendered.diagnostics, sources);
        for diagnostic in &rendered.diagnostics {
            report.err(format_args!("{}", locations.diagnostic_line(diagnostic)));
        }
    }
    let addon = (emission.shape == Shape::Addon && out.is_some())
        .then(|| emit_native_addon(program, &emitted.refused, emission, &mut omissions, report));
    if emission.product.is_some() {
        omissions.require_complete(emission.allow_partial)?;
    }
    refuse_if_the_emitter_declined(&emitted.diagnostics)?;

    let initializes = program
        .funcs
        .iter()
        .any(|func| func.name == hir::lower::MODULE_INIT)
        && !(emission.product.is_some()
            && emission.allow_partial
            && emitted
                .refused
                .iter()
                .any(|name| name == hir::lower::MODULE_INIT));
    let refused = prepared
        .diagnostics
        .iter()
        .filter(|d| d.code.starts_with("NTS1"))
        .count();
    // **From the emitter, not re-derived here.** This was
    // `c_identifier(emitted_name)` over `public_api`, which is a second
    // derivation of a fact `emit` already had -- and the two disagreed in both
    // directions. A program exporting `function stdin` and `const stdin_` gets
    // the symbols `stdin_` and `stdin__`, because a global whose spelling a
    // function already holds takes the trailing underscore (`c_global`); the old
    // expression wrote `stdin_` twice and never named `stdin__`, so `local: *`
    // hid the exported constant while `program.h` went on declaring it. In the
    // other direction an exported *class* has no C symbol at all -- the header
    // publishes its layout and nothing callable -- so the script named `Counter`,
    // which nothing answers to.
    let Some(out) = out else {
        report.text(format_args!("{}", emitted.writer.text()));
        return Ok(Wrote {
            initializes,
            refused,
            omissions,
            ..Wrote::default()
        });
    };

    let mut wrote = write_c_output(
        program,
        &emitted,
        out,
        emission,
        NativeOutput {
            refused,
            initializes,
            addon: addon.as_ref(),
        },
        report,
    )?;
    if let Some(rendered) = rendered {
        write_llvm_program(&mut locations, &rendered, out, emission, &mut wrote, report)?;
    }
    if let Some(census) = census {
        write_native_census(census, program, sources, out, emission, report)?;
    }
    wrote.omissions = omissions;
    wrote.initializer = symbols.function(hir::lower::MODULE_INIT);
    wrote.objc = program.objc;
    wrote.winappsdk = bind_winmd::winrt::uses_winappsdk(program);
    wrote.frameworks.clone_from(&program.native_frameworks);
    wrote.libraries.clone_from(&program.native_libraries);
    Ok(wrote)
}

fn emit_native_addon(
    program: &hir::Program,
    refused: &[String],
    emission: Emission<'_>,
    omissions: &mut build_manifest::Refusals,
    report: &mut EmissionReport,
) -> nts_codegen_napi::Addon {
    let addon = nts_codegen_napi::emit_with(program, refused);
    if emission.product.is_some() {
        for skipped in &addon.skipped {
            omissions.named("node-api bridge", &skipped.function, &skipped.reason);
            report.err(format_args!(
                "no wrapper for {}: {}",
                skipped.function, skipped.reason
            ));
        }
    }
    addon
}

fn native_census_sites<'a>(
    program: &hir::Program,
    sites: Option<&'a Result<hir::memory::EmissionSites, String>>,
) -> Result<Option<&'a hir::memory::EmissionSites>> {
    let Some(sites) = sites else {
        return Ok(None);
    };
    let sites = sites.as_ref().map_err(|why| anyhow::anyhow!("{why}"))?;
    anyhow::ensure!(
        !program.funcs.is_empty(),
        "the census program has no compiled entry"
    );
    anyhow::ensure!(
        sites.census.failure.is_none(),
        "allocation census did not complete: {:?}",
        sites.census.failure
    );
    Ok(Some(sites))
}

fn write_native_census(
    sites: &hir::memory::EmissionSites,
    program: &hir::Program,
    sources: &[nts_diagnostics::SourceFile],
    out: &Utf8Path,
    emission: Emission<'_>,
    report: &mut EmissionReport,
) -> Result<()> {
    let backend = if emission.llvm.is_some() { "llvm" } else { "c" };
    let manifest = memory_manifest(
        &format!("preparation: backend={backend} provider=ReferenceCounting"),
        sources,
        program,
        "census",
        serde_json::to_value(&sites.census)?,
    );
    std::fs::write(
        out.join("memory-census.json"),
        serde_json::to_vec(&manifest)?,
    )?;
    report.out(format_args!(
        "compile the census runtime with -DNTS_PROVIDER_RC -DNTS_MEMORY_CENSUS"
    ));
    Ok(())
}

/// The LLVM backend's rendering of `program`, written as `program.ll` and
/// compiled in place of `program.c`.
///
/// **The C emission's other files are the LLVM build's too.** The runtime,
/// `main.c` and the loop host are C whichever backend renders the program,
/// and linking them with an LLVM module is what the differential and the
/// macOS fixtures had been doing by hand; this makes it the build's.
///
/// A function the backend declines is fatal, as the C emitter's are: an
/// absent definition is an undefined symbol at the link, which names neither
/// the function nor the construct behind it.
fn write_llvm_program(
    locations: &mut SourceLocations<'_>,
    rendered: &nts_codegen_llvm::Emitted,
    out: &Utf8Path,
    emission: Emission<'_>,
    wrote: &mut Wrote,
    report: &mut EmissionReport,
) -> Result<()> {
    if emission.product.is_none() {
        for diagnostic in &rendered.diagnostics {
            report.err(format_args!("{}", locations.diagnostic_line(diagnostic)));
        }
    }
    if !(rendered.diagnostics.is_empty() || emission.product.is_some() && emission.allow_partial) {
        bail!(
            "the llvm backend declined {} function(s), each named above; build this product on the c backend",
            rendered.diagnostics.len()
        );
    }
    let path = out.join(PROGRAM_IR_NAME);
    std::fs::write(&path, &rendered.text).with_context(|| format!("writing {path}"))?;
    report.out(format_args!(
        "rendered {PROGRAM_IR_NAME} with the llvm backend, compiled in place of {PROGRAM_SOURCE_NAME}"
    ));
    for source in &mut wrote.sources {
        if source == PROGRAM_SOURCE_NAME {
            PROGRAM_IR_NAME.clone_into(source);
        }
    }
    Ok(())
}

/// Write the program, its runtime, and whatever the product's shape adds.
///
/// Split out of `emit_c` because that function was 112 lines and clippy says so
/// at 100. The seam is real rather than arbitrary: everything above decides
/// *what* the program is, and everything here decides what lands on disk.
#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn write_c_output(
    program: &hir::Program,
    emitted: &nts_codegen_c::Emitted,
    out: &Utf8Path,
    emission: Emission,
    output: NativeOutput<'_>,
    report: &mut EmissionReport,
) -> Result<Wrote> {
    let NativeOutput {
        refused,
        initializes,
        addon,
    } = output;
    // Read off `emitted` rather than taken as parameters. They were threaded in
    // from the caller for one revision, which is how the fact got two owners in
    // the first place.
    let published = emitted.exported_symbols.clone();
    let published_without_a_symbol = emitted.published_without_a_symbol.clone();
    // **`--main` decides what is written, not what survives**, and the variable
    // it replaced answered both. Reachability read `--main` or `--entry` above;
    // the standalone `main()` and its libuv host below are a `--main` question
    // only.
    let standalone = emission.shape == Shape::Executable;
    // The runtime is a translation unit of its own, so a buildable output is
    // three files rather than one.
    std::fs::create_dir_all(out).with_context(|| format!("creating {out}"))?;
    let program_path = out.join("program.c");
    std::fs::write(&program_path, emitted.writer.text())
        .with_context(|| format!("writing {program_path}"))?;
    // The runtime, plus the Unicode tables when this program converts case.
    // `support_files` is the one list, so that the several places which build a
    // program agree about it rather than each remembering.
    let support = emitted.support_files();
    // A reused output directory keeps no support file or notice this program
    // does not link: compiled with the output's other sources, a stale
    // `nts_normalize.c` would carry tables, unlicensed, into a program that
    // never normalizes.
    let notices = out.join("notices");
    if notices.exists() {
        std::fs::remove_dir_all(&notices).with_context(|| format!("removing {notices}"))?;
    }
    for name in nts_codegen_c::every_support_name() {
        let stale = out.join(name);
        if !support.iter().any(|file| file.name == name) && stale.is_file() {
            std::fs::remove_file(&stale).with_context(|| format!("removing {stale}"))?;
        }
    }
    for file in &support {
        file.write(out.as_std_path())?;
    }
    let extra: Vec<&str> = support
        .iter()
        .filter(|file| file.compiled)
        .map(|file| file.name)
        .collect();
    // `--main` adds the entry point of a standalone program: evaluate the
    // module, run the loop until nothing is left, shut down. The libuv host
    // comes with it, because a program needs a loop and an embedder with its
    // own supplies a different one.
    if standalone {
        // **A standalone program whose module initialiser was declined does
        // nothing, and must say so.** Dropping the call from `main.c` above
        // makes the artifact *consistent* -- it links -- and consistency is not
        // the whole of the question: a program that evaluates none of its
        // top-level code and exits 0 is a quieter failure than one that will not
        // link, and the quiet one is the worse of the two.
        //
        // So the decline is fatal here rather than a note. `emit-c` printed
        // `NTS2008` on stderr and exited 0 while writing an unlinkable program;
        // the artifact is fixed above and the exit status is fixed here, because
        // either alone leaves a way to believe the build worked.
        if !(emission.product.is_some() && emission.allow_partial)
            && program
                .funcs
                .iter()
                .any(|func| func.name == hir::lower::MODULE_INIT)
            && emitted
                .refused
                .iter()
                .any(|name| name == hir::lower::MODULE_INIT)
        {
            anyhow::bail!(
                "this program's top-level code was declined by the C backend, so a standalone \
                 build would evaluate none of it; the decline is reported above"
            );
        }
        let host = emission
            .host
            .context(
                "a standalone program needs an event loop, and this build's profile provides \
                 none of nts's: its host runs its own (`nts providers` says why)",
            )?
            .for_program(program);
        let program_unit = if emission.llvm.is_some() {
            PROGRAM_IR_NAME
        } else {
            PROGRAM_SOURCE_NAME
        };
        write_standalone(
            program,
            out,
            &Linked {
                program_file: program_unit,
                sources: &extra,
                witness: !emitted.witness.is_empty(),
                declined: &emitted.refused,
            },
            emission.linking,
            host,
            report,
        )?;
        return Ok(Wrote {
            sources: std::iter::once(program_unit.to_owned())
                .chain(extra.iter().map(|name| (*name).to_owned()))
                .chain([
                    "main.c".to_owned(),
                    nts_codegen_c::UV_HOST_SOURCE_NAME.to_owned(),
                ])
                .chain(host.source().map(str::to_owned))
                .collect(),
            published,
            published_without_a_symbol,
            refused,
            initializes,
            ..Wrote::default()
        });
    }

    // `--napi` adds the Node-API wrapper, which is what makes the compiled
    // program callable from JavaScript -- and therefore what lets node's own
    // test suite run against it. Node is a harness here, not a runtime: nothing
    // this writes enters a shipped binary.
    if emission.shape == Shape::Addon {
        let addon = addon.context("an addon emission has its bridge output")?;
        let addon_path = out.join(nts_codegen_napi::ADDON_SOURCE_NAME);
        addon
            .write_into(out.as_std_path())
            .with_context(|| format!("writing {addon_path} and its export manifest"))?;
        if emission.product.is_none() {
            for skipped in &addon.skipped {
                report.err(format_args!(
                    "no wrapper for {}: {}",
                    skipped.function, skipped.reason
                ));
            }
        }
        report.out(format_args!(
            "wrote program.c, program.h, {}, {} to {out}",
            extra.join(", "),
            nts_codegen_napi::ADDON_SOURCE_NAME
        ));
        return Ok(Wrote {
            sources: std::iter::once("program.c".to_owned())
                .chain(extra.iter().map(|name| (*name).to_owned()))
                .chain(std::iter::once(
                    nts_codegen_napi::ADDON_SOURCE_NAME.to_owned(),
                ))
                .collect(),
            published,
            published_without_a_symbol,
            refused,
            initializes,
            ..Wrote::default()
        });
    }

    // The witness is named rather than written silently. It is the only output
    // whose value depends on a consumer choosing to include it, and an artifact
    // nobody is told about reads, later, as one that was never generated.
    let witness = if emitted.witness.is_empty() {
        String::new()
    } else {
        format!(", {}", nts_codegen_c::NATIVE_WITNESS_NAME)
    };
    report.out(format_args!(
        "wrote program.c, program.h, {}{witness} to {out}",
        extra.join(", ")
    ));
    // The provider is half a runtime decision. Reference counting needs each
    // object to be its own allocation so that the last release can hand it back;
    // the bump allocator the default uses cannot free anything. Compiling the
    // runtime without this define while the program counts references balances
    // the counts and still grows the heap, which is the quiet failure worth
    // spending two lines of output to prevent.
    if selected_provider() == hir::Memory::ReferenceCounting {
        report.out(format_args!("compile the runtime with -DNTS_PROVIDER_RC"));
    }
    Ok(Wrote {
        sources: std::iter::once("program.c".to_owned())
            .chain(extra.iter().map(|name| (*name).to_owned()))
            .collect(),
        published,
        published_without_a_symbol,
        refused,
        initializes,
        ..Wrote::default()
    })
}

/// `nts deps`: acquire dependency source, and report on what was not acquired.
fn deps(rest: &[String]) -> Result<()> {
    // `--help` must not fall through to a real run: this command *writes*, and
    // an accidental invocation once generated a config in a repository root
    // that nobody asked it about.
    if rest.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!(
            "nts deps [tsconfig] [--dry-run] [--verbose] [--json]\n\n\
             Acquires the TypeScript behind this project's dependencies and\n\
             reports what could not be acquired. Writes <workspace>/.nts/ and\n\
             <project>/tsconfig.nts.json; never touches anything else.\n\n\
             --dry-run   report only, write nothing\n\
             --verbose   show every specifier mapping\n\
             --json      the same report, for a machine"
        );
        return Ok(());
    }
    let tsconfig = named_project(rest)?;
    // The project is the directory holding `package.json`, which is where the
    // tsconfig lives in every layout this has been pointed at so far.
    let dir = tsconfig
        .parent()
        .map_or_else(|| Utf8PathBuf::from("."), Utf8Path::to_path_buf);
    let options = nts_deps::Options {
        dry_run: rest.iter().any(|arg| arg == "--dry-run"),
        checker_count: checkers::from_process()?,
    };
    let mut acquisition = nts_deps::acquire(&dir, &tsconfig, &options)?;
    nts_deps::check_acquisition(&mut acquisition, &tsconfig, &options)?;
    if rest.iter().any(|arg| arg == "--json") {
        println!("{}", nts_deps::report::json(&acquisition));
    } else {
        print!(
            "{}",
            nts_deps::report::render(&acquisition, rest.iter().any(|arg| arg == "--verbose"))
        );
    }
    Ok(())
}

/// What a bridge converts, as the dumps print it: `, boxing 1 by
/// cairo_gobject_context_get_type`, `, an array of 1 counted by 2`.
fn bridging_note(bridging: &nts_core::hir::Bridging) -> String {
    use std::fmt::Write as _;
    let mut note = bridging
        .boxed
        .iter()
        .fold(String::new(), |mut note, parameter| {
            let _ = write!(note, ", boxing {} by {}", parameter.at, parameter.get_type);
            note
        });
    for array in &bridging.arrays {
        let _ = write!(
            note,
            ", an array of {} counted by {}",
            array.at, array.length_at
        );
    }
    note
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod header_spelling_tests {
    use super::header_as_included;
    use camino::Utf8Path;

    /// A generated binding names its header as the program's C includes it,
    /// never by where this checkout keeps it: the binding is checked in, and an
    /// absolute path compiled every other tree against the shared checkout's
    /// header until a move left nothing there.
    #[test]
    fn a_package_header_is_named_from_its_native_directory() {
        let package = Utf8Path::new("/work/packages/crypto-core");
        let named = |dir: &str, header: &str| {
            header_as_included(&package.join(dir), &package.join(header)).unwrap()
        };
        assert_eq!(named("native", "native/digest.h"), "\"digest.h\"");
        assert_eq!(
            named("native/linux", "native/linux/scheduler.h"),
            "\"scheduler.h\""
        );
        assert_eq!(
            named("./native", "native/./include/../digest.h"),
            "\"digest.h\""
        );
        assert_eq!(named("src", "include/digest.h"), "\"../include/digest.h\"");
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod runtime_notice_tests {
    use super::{package_ios_app, package_macos_app};
    use camino::Utf8PathBuf;

    #[test]
    fn application_bundles_carry_the_selected_runtime_notices() {
        let directory =
            Utf8PathBuf::from_path_buf(crate::bind_scratch::directory("program-notices").unwrap())
                .unwrap();
        let executable = directory.join("example");
        std::fs::write(&executable, "fixture executable").unwrap();
        let relative = "component/LICENSE";
        let notices = directory.join("notices");
        std::fs::create_dir_all(notices.join("component")).unwrap();
        std::fs::write(notices.join(relative), "full component license\n").unwrap();
        let product = serde_json::from_value(serde_json::json!({
            "kind": "application", "entry": "main.ts", "id": "org.nts.example"
        }))
        .unwrap();
        let target = serde_json::from_value(serde_json::json!({
            "id": "macos", "os": "macos", "backend": "c", "profile": "macos"
        }))
        .unwrap();
        let bundle = package_macos_app("example", &product, &executable, &target, &[]).unwrap();
        assert_eq!(
            std::fs::read_to_string(bundle.join("Contents/Resources/notices").join(relative))
                .unwrap(),
            "full component license\n"
        );
        let bundle = package_ios_app("example", &product, &executable, &target, &[]).unwrap();
        assert_eq!(
            std::fs::read_to_string(bundle.join("notices").join(relative)).unwrap(),
            "full component license\n"
        );
        std::fs::remove_dir_all(directory).unwrap();
    }
}

#[cfg(test)]
#[path = "../../../compiler/test-support/scratch.rs"]
mod scratch;
