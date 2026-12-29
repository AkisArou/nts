//! JVM launches used by tests and build/gate tools share one flag policy.
//! No test attaches jstat. Perfdata's shared /tmp files can collide under load
//! and put VM warnings into the program output a test is comparing.
use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;

const VM_FLAGS: &str = include_str!("../../../runtime/jvm/test-vm-flags.txt");

/// `javap`, and `javac` over a test's few files, exit before the JVM's
/// optimising compiler has paid for itself. With only its first compiler,
/// compiling the whole Java runtime takes a third of the CPU time and half the
/// memory. A project of 1,000 files takes longer with it: [`project_javac`].
const SHORT_LIVED: &str = "-XX:TieredStopAtLevel=1";

/// Flags for a JVM application, including a JVM behind a resource wrapper.
pub fn vm_flags() -> impl Iterator<Item = &'static str> {
    VM_FLAGS.split_whitespace()
}

/// Construct a JDK/Android tool command without shared performance-data files.
/// Non-JVM tools pass through unchanged, so test helpers can use one builder.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    // The command line would override what a person asks of every JVM there.
    let chosen = std::env::var_os("JAVA_TOOL_OPTIONS").is_some_and(|it| !it.is_empty());
    command_with(program.as_ref(), (!chosen).then_some(SHORT_LIVED))
}

/// The `javac` of a build, whose project decides how much there is to compile:
/// every compiler of the JVM is left to it.
#[must_use]
pub fn project_javac() -> Command {
    command_with(OsStr::new("javac"), None)
}

fn command_with(program: &OsStr, short_lived: Option<&'static str>) -> Command {
    let name = Path::new(program)
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or_default();
    let name = name.trim_end_matches(".exe").trim_end_matches(".bat");
    let mut command = Command::new(program);
    match name {
        "java" => {
            command.args(vm_flags());
        }
        "javac" | "javap" => {
            command.args(
                vm_flags()
                    .chain(short_lived)
                    .map(|flag| format!("-J{flag}")),
            );
        }
        "jar" | "jmod" | "jdeps" | "javadoc" | "jlink" | "keytool" => {
            command.args(vm_flags().map(|flag| format!("-J{flag}")));
        }
        "d8" | "r8" | "apksigner" => {
            // Android shell launchers prepend the JVM dash themselves.
            command.args(vm_flags().map(|flag| format!("-J{}", flag.trim_start_matches('-'))));
        }
        _ => {}
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_jvm_launcher_suppresses_shared_perfdata() {
        for tool in [
            "java",
            "javac",
            "javap",
            "jar",
            "jmod",
            "d8",
            "r8",
            "apksigner",
        ] {
            let expected: &[&str] = match tool {
                "java" => &["-XX:-UsePerfData"],
                "d8" | "r8" | "apksigner" => &["-JXX:-UsePerfData"],
                "javac" | "javap" => &["-J-XX:-UsePerfData", "-J-XX:TieredStopAtLevel=1"],
                _ => &["-J-XX:-UsePerfData"],
            };
            let arguments = |short_lived| {
                command_with(OsStr::new(tool), short_lived)
                    .get_args()
                    .map(|argument| argument.to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
            };
            assert_eq!(arguments(Some(SHORT_LIVED)), expected, "{tool}");
            // With a person's own JVM options, only the perfdata flag is added.
            assert_eq!(arguments(None), expected[..1], "{tool}");
        }
        assert_eq!(
            command("clang").get_args().collect::<Vec<_>>(),
            Vec::<&OsStr>::new()
        );
    }
}
