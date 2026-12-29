//! The runtime's C sources, compiled once for a whole test program.
//!
//! Most native cases link `nts_runtime.c`, and clang takes seconds over it,
//! so a harness that compiled it for every case spent nearly all of its time
//! on the same file under the same flags. This runs a test's clang command, but
//! builds each runtime source it names (`nts_*.c`) as an object first, and gives
//! that object to every later command that would have built the same one: the
//! same flags, the same source, and the same bytes in every file the source can
//! include. A test that edits its copy of the runtime therefore gets an object
//! of its own.
//!
//! A command this cannot split that way runs exactly as written. So does one
//! whose runtime source fails or warns, so clang's own words reach the test.
//! An object holds the paths its first command spelled, in `__FILE__` and in a
//! sanitizer's reports; no test may compare those.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError};

/// What one object is made of. Two commands with equal recipes build the same
/// object.
#[derive(PartialEq, Eq, Hash)]
struct Recipe {
    source: OsString,
    /// The compile's flags, with the source's own directory spelled `.`.
    flags: Vec<String>,
    /// Where the flags' relative paths start, when not the source's directory.
    directory: Option<PathBuf>,
    files: Files,
}

/// Every name a source or a file it includes could include, in each directory
/// it could be found in, with its bytes; `None` is no such file.
type Files = Vec<(PathBuf, Option<Arc<[u8]>>)>;

/// An object's bytes, or nothing when its compile failed or said anything.
type Object = Arc<OnceLock<Option<Arc<[u8]>>>>;

static OBJECTS: LazyLock<Mutex<HashMap<Recipe, Object>>> = LazyLock::new(Mutex::default);
/// Each distinct file's bytes, held once however many recipes name it.
static FILES: LazyLock<Mutex<HashSet<Arc<[u8]>>>> = LazyLock::new(Mutex::default);

pub(crate) trait RuntimeObjects {
    /// [`Command::output`], for a clang command: each runtime source it names
    /// is built once for the whole test program.
    fn output_with_runtime_objects(&mut self) -> io::Result<Output>;
}

impl RuntimeObjects for Command {
    fn output_with_runtime_objects(&mut self) -> io::Result<Output> {
        match Split::of(self).and_then(Split::objects) {
            Some(built) => built.finish(),
            None => self.output(),
        }
    }
}

/// A clang command, taken apart into its compiles and its link.
struct Split {
    directory: PathBuf,
    arguments: Vec<String>,
    /// The runtime sources' places in `arguments`.
    runtime: Vec<usize>,
    /// Whether another input is left for the command to compile or link.
    others: bool,
    /// The flags each compile takes.
    flags: Vec<String>,
    /// Where the command's output goes, when it says.
    out: Option<String>,
    /// `-c`: the runtime's objects are the command's own output.
    compile_only: bool,
}

/// Flags that change what a command makes, or read a file no recipe names.
const UNSPLIT: &[&str] = &["-", "-E", "-S", "-emit-llvm", "-fsyntax-only", "-v", "-###"];
const UNSPLIT_PREFIXES: &[&str] = &[
    "-M",
    "-include",
    "-imacros",
    "-save-temps",
    "-fprofile",
    "--coverage",
    "-x",
    "-d",
    "@",
];
/// Flags whose value is the next argument.
const COMPILE_VALUES: &[&str] = &[
    "-I", "-isystem", "-iquote", "-D", "-U", "-target", "-Xclang",
];
const LINK_VALUES: &[&str] = &["-L", "-l", "-framework", "-Xlinker", "-z"];
const LINK_FLAGS: &[&str] = &["-shared", "-rdynamic", "-static", "-pie", "-no-pie"];
const LINK_PREFIXES: &[&str] = &["-l", "-L", "-Wl,", "-fuse-ld="];
const INPUTS: &[&str] = &["c", "ll", "bc", "o", "a", "so", "s", "S", "cpp", "m"];

impl Split {
    fn of(command: &Command) -> Option<Self> {
        if command.get_program() != "clang" || command.get_envs().next().is_some() {
            return None;
        }
        let arguments = command
            .get_args()
            .map(|argument| argument.to_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()?;
        let directory = match command.get_current_dir() {
            Some(directory) => directory.to_owned(),
            None => std::env::current_dir().ok()?,
        };
        let mut split = Self {
            directory,
            runtime: Vec::new(),
            others: false,
            flags: Vec::new(),
            out: None,
            compile_only: false,
            arguments: Vec::new(),
        };
        let mut at = 0;
        while let Some(argument) = arguments.get(at) {
            let name = argument.as_str();
            let value = arguments.get(at + 1);
            if UNSPLIT.contains(&name) || UNSPLIT_PREFIXES.iter().any(|it| name.starts_with(it)) {
                return None;
            }
            if name == "-c" {
                split.compile_only = true;
            } else if name == "-o" {
                split.out = Some(value?.clone());
                at += 1;
            } else if COMPILE_VALUES.contains(&name) {
                split.flags.extend([argument.clone(), value?.clone()]);
                at += 1;
            } else if LINK_VALUES.contains(&name) {
                value?;
                at += 1;
            } else if LINK_FLAGS.contains(&name)
                || LINK_PREFIXES.iter().any(|it| name.starts_with(it))
            {
            } else if name.starts_with('-') {
                split.flags.push(argument.clone());
            } else if is_runtime_source(Path::new(name)) {
                split.runtime.push(at);
            } else if Path::new(name)
                .extension()
                .is_some_and(|it| INPUTS.iter().any(|known| it == *known))
            {
                split.others = true;
            } else {
                return None;
            }
            at += 1;
        }
        split.arguments = arguments;
        // `-c` names its output only for a single source.
        let named = split.out.is_some();
        (!split.runtime.is_empty()
            && if split.compile_only {
                !named || split.runtime.len() == 1 && !split.others
            } else {
                named
            })
        .then_some(split)
    }

    /// Every runtime source as an object, or nothing when one has none.
    fn objects(self) -> Option<Built> {
        let objects = self
            .runtime
            .iter()
            .map(|&at| {
                // Read outside the lock: a recipe is over a megabyte of files.
                let recipe = self.recipe(&self.directory.join(&self.arguments[at]))?;
                let object = Arc::clone(
                    OBJECTS
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .entry(recipe)
                        .or_default(),
                );
                // One command compiles; the others that want this object wait.
                let bytes = object.get_or_init(|| self.compile(at)).clone()?;
                Some((at, bytes))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Built {
            split: self,
            objects,
        })
    }

    fn recipe(&self, source: &Path) -> Option<Recipe> {
        let home = source.parent()?;
        let spelled = home.to_str()?;
        let mut search = vec![home.to_owned()];
        let mut after = "";
        for flag in &self.flags {
            let directory = ["-isystem", "-iquote", "-I"]
                .iter()
                .find_map(|it| flag.strip_prefix(it))
                .filter(|it| !it.is_empty())
                .or_else(|| {
                    ["-isystem", "-iquote", "-I"]
                        .contains(&after)
                        .then_some(flag)
                });
            if let Some(directory) = directory {
                search.push(self.directory.join(directory));
            }
            after = flag;
        }
        Some(Recipe {
            source: source.file_name()?.to_owned(),
            flags: self
                .flags
                .iter()
                .map(|flag| flag.replace(spelled, "."))
                .collect(),
            directory: (self.directory != home).then(|| self.directory.clone()),
            files: includable(source, home, &search)?,
        })
    }

    fn compile(&self, at: usize) -> Option<Arc<[u8]>> {
        let object = self.object_path(at);
        let compiled = Command::new("clang")
            .current_dir(&self.directory)
            .args(&self.flags)
            .args(["-c", &self.arguments[at], "-o"])
            .arg(&object)
            .output()
            .ok()?;
        let bytes = std::fs::read(&object);
        // The place is the command's own; what it made is not.
        let _ = std::fs::remove_file(&object);
        (compiled.status.success() && compiled.stdout.is_empty() && compiled.stderr.is_empty())
            .then_some(bytes.ok()?.into())
    }

    /// Where this command holds a runtime source's object: what `-c` makes, or
    /// a name beside the linked output that no other command uses.
    fn object_path(&self, at: usize) -> PathBuf {
        let source = Path::new(&self.arguments[at]);
        self.directory.join(match &self.out {
            Some(out) if self.compile_only => PathBuf::from(out),
            Some(out) => {
                let stem = source.file_stem().unwrap_or_default().to_string_lossy();
                PathBuf::from(format!("{out}.{stem}.{at}.o"))
            }
            None => PathBuf::from(source.file_name().unwrap_or_default()).with_extension("o"),
        })
    }
}

/// A command whose runtime sources are all objects.
struct Built {
    split: Split,
    objects: Vec<(usize, Arc<[u8]>)>,
}

impl Built {
    fn finish(self) -> io::Result<Output> {
        let split = &self.split;
        let mut arguments: Vec<OsString> = split.arguments.iter().map(OsString::from).collect();
        let mut made = Vec::new();
        for (at, bytes) in &self.objects {
            let path = split.object_path(*at);
            std::fs::write(&path, bytes)?;
            arguments[*at] = path.clone().into();
            made.push(path);
        }
        if split.compile_only {
            // Only the other sources are left to compile, if there are any.
            for (at, _) in self.objects.iter().rev() {
                arguments.remove(*at);
            }
            if !split.others {
                return Ok(Output {
                    status: std::process::ExitStatus::default(),
                    stdout: Vec::new(),
                    stderr: Vec::new(),
                });
            }
        } else {
            // With no C left to compile, its flags have no use to warn about.
            arguments.push("-Wno-unused-command-line-argument".into());
        }
        let output = Command::new("clang")
            .current_dir(&split.directory)
            .args(arguments)
            .output();
        if !split.compile_only {
            for path in made {
                std::fs::remove_file(path)?;
            }
        }
        output
    }
}

fn is_runtime_source(path: &Path) -> bool {
    path.extension() == Some(OsStr::new("c"))
        && path
            .file_name()
            .and_then(OsStr::to_str)
            .is_some_and(|name| name.starts_with("nts_"))
}

/// The source and every file it could include, transitively: each name in
/// quotes or angle brackets on a preprocessor line, looked for beside the file
/// that names it and in each searched directory. A name found nowhere there is
/// a system header, or no header at all; that it was absent is what counts.
fn includable(source: &Path, home: &Path, search: &[PathBuf]) -> Option<Files> {
    let mut files = Vec::new();
    let mut seen = HashSet::new();
    let mut waiting = vec![source.to_owned()];
    while let Some(path) = waiting.pop() {
        if !seen.insert(path.clone()) {
            continue;
        }
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => Some(shared(bytes)),
            // A directory, or a "file" whose name is some macro's text.
            Err(_) => None,
        };
        if let Some(bytes) = &bytes {
            let text = std::str::from_utf8(bytes).ok()?;
            for name in text.lines().filter_map(directive).flat_map(names) {
                let beside = path.parent().into_iter();
                waiting.extend(
                    beside
                        .chain(search.iter().map(PathBuf::as_path))
                        .map(|it| it.join(name)),
                );
            }
        }
        let spelled = path.strip_prefix(home).map_or(path.clone(), Path::to_owned);
        files.push((spelled, bytes));
    }
    files.sort_unstable();
    Some(files)
}

fn shared(bytes: Vec<u8>) -> Arc<[u8]> {
    let mut files = FILES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(held) = files.get(bytes.as_slice()) {
        return Arc::clone(held);
    }
    let bytes: Arc<[u8]> = bytes.into();
    files.insert(Arc::clone(&bytes));
    bytes
}

fn directive(line: &str) -> Option<&str> {
    line.trim_start().strip_prefix('#')
}

/// Every text between two quotes, or between angle brackets.
fn names(directive: &str) -> impl Iterator<Item = &str> {
    let quoted = directive.split('"').skip(1).step_by(2);
    let bracketed = directive
        .split('<')
        .skip(1)
        .filter_map(|rest| rest.split_once('>').map(|(name, _)| name));
    quoted.chain(bracketed).filter(|name| !name.is_empty())
}
