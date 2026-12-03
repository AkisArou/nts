use anyhow::{Result, bail};

pub(super) const USAGE: &str = "Usage: nts-bench [--root <tree>] [--sitting <dir>] [case ...]
       nts-bench [--root <tree>] --group <name>
       nts-bench [--root <tree>] --count [--count-driver <file>] [--out <dir>] [--counts <file>] [case ...]
       nts-bench [--root <tree>] --render [run.json]
       nts-bench --help

With no case names, measures every benchmark case. Explicit case names select
only those rows. `--group <name>` measures exactly the rows the foundation
page naming that group declares, and combines with `--count`. --count prints
each selected row's instruction counts per column instead of timing it: fixed
work counted on any CPU outside 4-5, with no measurement lock. With --count,
--out builds in that directory instead of the tree's target/bench, so counts of
different rows can run at once, and --counts writes each row's structured
native counts there, one JSON line per row. --render
renders a saved run without measuring workloads. --sitting writes a sealed
review sitting and full.md to a fresh scratch directory outside the tree,
without publishing or committing results. It combines with --group.";

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Command {
    Help,
    Measure(Vec<String>),
    Render(Option<String>),
    Count(Vec<String>),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Arguments {
    pub(super) root: Option<String>,
    pub(super) journal: Option<String>,
    pub(super) sitting: Option<String>,
    pub(super) group: Option<String>,
    /// `--count` only: the build directory, instead of the tree's `target/bench`.
    pub(super) out: Option<String>,
    /// `--count` only: where each row's structured counts go, one JSON line a row.
    pub(super) counts: Option<String>,
    /// `--count` only: the instruction-count driver supplied by the measuring controller.
    pub(super) count_driver: Option<String>,
    pub(super) command: Command,
}

pub(super) fn parse(args: impl IntoIterator<Item = String>) -> Result<Arguments> {
    let mut args = args.into_iter().peekable();
    let mut root = None;
    let mut journal = None;
    let mut sitting = None;
    let mut group = None;
    let mut out = None;
    let mut counts = None;
    let mut count_driver = None;
    let mut command = None;
    let mut cases = Vec::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--root" => value(&mut args, "--root", "a path", &mut root)?,
            "--help" | "-h" => set_command(&mut command, Command::Help)?,
            "--sitting" => value(&mut args, "--sitting", "a path", &mut sitting)?,
            "--journal" => value(&mut args, "--journal", "a path", &mut journal)?,
            "--group" => value(&mut args, "--group", "a name", &mut group)?,
            "--out" => value(&mut args, "--out", "a path", &mut out)?,
            "--counts" => value(&mut args, "--counts", "a path", &mut counts)?,
            "--count-driver" => value(&mut args, "--count-driver", "a path", &mut count_driver)?,
            "--render" => {
                let path = args.peek().is_some_and(|next| !next.starts_with('-'));
                let path = path.then(|| args.next().expect("peeked render path"));
                set_command(&mut command, Command::Render(path))?;
            }
            "--count" | "--count-prepare" => set_command(&mut command, Command::Count(vec![]))?,
            value if value.starts_with('-') => bail!("unknown option `{value}`"),
            _ => cases.push(arg),
        }
    }
    if matches!(command, Some(Command::Help | Command::Render(_))) && !cases.is_empty() {
        bail!("case names cannot be combined with --help or --render");
    }
    if group.is_some()
        && (matches!(command, Some(Command::Help | Command::Render(_))) || !cases.is_empty())
    {
        bail!(
            "`--group` selects its rows on its own; it cannot be combined with case names, --help or --render"
        );
    }
    if matches!(command, Some(Command::Count(_))) && journal.is_some() {
        bail!("`--count` records no run to journal");
    }
    if (out.is_some() || counts.is_some()) && !matches!(command, Some(Command::Count(_))) {
        bail!("`--out` and `--counts` belong to --count");
    }
    if count_driver.is_some() && !matches!(command, Some(Command::Count(_))) {
        bail!("`--count-driver` belongs to --count");
    }
    if sitting.is_some() && (command.is_some() || journal.is_some()) {
        bail!(
            "`--sitting` combines only with measurement; not --count, --render, --help or --journal"
        );
    }
    Ok(Arguments {
        root,
        journal,
        sitting,
        group,
        out,
        counts,
        count_driver,
        command: match command {
            Some(Command::Count(_)) => Command::Count(cases),
            command => command.unwrap_or(Command::Measure(cases)),
        },
    })
}

/// An option's one value, which must follow it and be given once.
fn value(
    args: &mut impl Iterator<Item = String>,
    flag: &str,
    what: &str,
    slot: &mut Option<String>,
) -> Result<()> {
    let Some(given) = args.next().filter(|next| !next.starts_with('-')) else {
        bail!("`{flag}` needs {what} after it");
    };
    if slot.replace(given).is_some() {
        bail!("`{flag}` was supplied more than once");
    }
    Ok(())
}

fn set_command(selected: &mut Option<Command>, command: Command) -> Result<()> {
    if selected.replace(command).is_some() {
        bail!("choose one command: --help, --render, --count or measurement");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(args: &[&str]) -> impl Iterator<Item = String> {
        args.iter().map(|arg| (*arg).to_owned())
    }

    #[test]
    fn help_is_a_command_before_any_repository_or_measurement_setup() {
        for flag in ["--help", "-h"] {
            let args = parse(argv(&["--root", "/does/not/exist", flag]))
                .expect("valid benchmark arguments");
            assert_eq!(args.command, Command::Help);
            assert!(USAGE.contains("Usage: nts-bench"));
        }
    }

    #[test]
    fn unknown_options_refuse_by_name_instead_of_selecting_all_cases() {
        for flag in ["--helpp", "--unknown=value", "-x"] {
            let error = parse(argv(&[flag]))
                .expect_err("unknown flags are rejected")
                .to_string();
            assert_eq!(error, format!("unknown option `{flag}`"));
        }
    }

    #[test]
    fn count_driver_is_an_explicit_input_of_count_mode() {
        let args = parse(argv(&[
            "--count",
            "--count-driver",
            "/controller/driver.ts",
        ]))
        .expect("count mode accepts an explicit driver");
        assert_eq!(args.count_driver.as_deref(), Some("/controller/driver.ts"));
        assert!(parse(argv(&["--count-driver", "/controller/driver.ts"])).is_err());
        assert!(parse(argv(&["--count", "--count-driver"])).is_err());
    }

    #[test]
    fn measurement_and_render_inputs_have_one_parse() {
        assert_eq!(
            parse(argv(&[])).expect("valid benchmark arguments").command,
            Command::Measure(vec![])
        );
        let args =
            parse(argv(&["--root", "/tree", "fib", "loop"])).expect("valid benchmark arguments");
        assert_eq!(args.root.as_deref(), Some("/tree"));
        assert_eq!(
            args.command,
            Command::Measure(vec!["fib".into(), "loop".into()])
        );
        assert_eq!(
            parse(argv(&["--render"]))
                .expect("valid benchmark arguments")
                .command,
            Command::Render(None)
        );
        assert_eq!(
            parse(argv(&["--render", "run.json"]))
                .expect("valid benchmark arguments")
                .command,
            Command::Render(Some("run.json".into()))
        );
        assert!(parse(argv(&["--root"])).is_err());
        assert!(parse(argv(&["--root", "--help"])).is_err());
        assert!(parse(argv(&["--root", "a", "--root", "b"])).is_err());
        assert!(parse(argv(&["--render", "run.json", "fib"])).is_err());
    }

    #[test]
    fn a_group_is_its_own_selection() {
        let args = parse(argv(&["--root", "/tree", "--group", "maps"]))
            .expect("valid benchmark arguments");
        assert_eq!(args.group.as_deref(), Some("maps"));
        assert_eq!(args.command, Command::Measure(vec![]));
        for case in [
            &["--group"][..],
            &["--group", "maps", "--group", "json"],
            &["--group", "maps", "fib"],
            &["fib", "--group", "maps"],
            &["--group", "maps", "--render"],
            &["--group", "maps", "--help"],
        ] {
            assert!(parse(argv(case)).is_err(), "{case:?}");
        }
    }

    #[test]
    fn sitting_selects_only_the_measurement_destination() {
        let args = parse(argv(&["--sitting", "/scratch", "fib"])).expect("valid sitting");
        assert_eq!(args.sitting.as_deref(), Some("/scratch"));
        assert_eq!(args.command, Command::Measure(vec!["fib".into()]));
        assert!(parse(argv(&["--sitting", "/scratch", "--group", "maps"])).is_ok());
        for case in [
            &["--sitting"][..],
            &["--sitting", "--count"],
            &["--sitting", "a", "--sitting", "b"],
            &["--sitting", "a", "--count"],
            &["--sitting", "a", "--render"],
            &["--sitting", "a", "--help"],
            &["--sitting", "a", "--journal", "b"],
        ] {
            assert!(parse(argv(case)).is_err(), "{case:?}");
        }
    }

    #[test]
    fn count_takes_case_names_and_combines_with_a_group() {
        assert_eq!(
            parse(argv(&["--count"]))
                .expect("valid benchmark arguments")
                .command,
            Command::Count(vec![])
        );
        let args = parse(argv(&["--count", "fib", "loop"])).expect("valid benchmark arguments");
        assert_eq!(
            args.command,
            Command::Count(vec!["fib".into(), "loop".into()])
        );
        let grouped =
            parse(argv(&["--count", "--group", "maps"])).expect("valid benchmark arguments");
        assert_eq!(grouped.group.as_deref(), Some("maps"));
        assert_eq!(grouped.command, Command::Count(vec![]));
        assert!(parse(argv(&["--count", "--journal", "run.log"])).is_err());
        assert!(parse(argv(&["--count", "--count"])).is_err());
        assert!(parse(argv(&["--count", "--render"])).is_err());
    }

    #[test]
    fn a_count_alone_takes_its_own_build_directory_and_counts_file() {
        let args = parse(argv(&[
            "--count", "--out", "/o", "--counts", "/c.jsonl", "fib",
        ]))
        .expect("valid count arguments");
        assert_eq!(args.out.as_deref(), Some("/o"));
        assert_eq!(args.counts.as_deref(), Some("/c.jsonl"));
        assert_eq!(args.command, Command::Count(vec!["fib".into()]));
        for case in [
            &["--out", "/o", "fib"][..],
            &["--counts", "/c", "--render"],
            &["--count", "--out"],
            &["--count", "--counts", "a", "--counts", "b"],
        ] {
            assert!(parse(argv(case)).is_err(), "{case:?}");
        }
    }
}
