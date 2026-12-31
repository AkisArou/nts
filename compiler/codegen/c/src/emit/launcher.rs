use super::support::LoopHost;

/// The `main` of a standalone program.
///
/// What an executable *is*, in one function: evaluate the module, then run the
/// loop until nothing is left, then shut down. That is what node does with
/// `node main.js`, and it is why the module's top-level code is the program
/// rather than some exported entry point being one.
///
/// `initializes` is whether the program has any top-level code. A program that
/// is only declarations has nothing to evaluate, and calling a function that
/// was never emitted is a link error.
#[must_use]
pub fn standalone_main(initializes: bool) -> String {
    main_for(MainShape {
        initializes,
        ..MainShape::default()
    })
}

/// [`standalone_main`] for a program that runs `GLib`'s main loop itself --
/// every GTK application, whose `g_application_run` blocks inside module
/// evaluation until it quits.
///
/// Two lines differ. The libuv host is attached to `GLib`'s default context, so
/// that loop turns this one while it runs (`nts_glib_host.h`); and a callback
/// returning to it is made a checkpoint, so a promise settled in a signal
/// handler runs its reactions before the next event rather than after the
/// window closes (`nts_checkpoint_after_callbacks`). Both before module
/// evaluation, because the flag must never change after it starts.
#[must_use]
pub fn standalone_main_in_glib(initializes: bool) -> String {
    main_for(MainShape {
        initializes,
        host: LoopHost::Glib,
        ..MainShape::default()
    })
}

/// What a standalone program's `main` has to do besides run the loop.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MainShape {
    /// The program has top-level code, so `module__init` exists and runs.
    pub initializes: bool,
    /// A module of the program awaits at its top level, so `module__unsettled`
    /// exists: whether evaluation is still waiting once nothing is left to run,
    /// which node ends with exit status 13.
    pub waits: bool,
    /// Whose loop turns libuv's: see [`LoopHost`].
    pub host: LoopHost,
    /// The program sends Objective-C messages, so an autorelease pool is in
    /// place for the whole run.
    ///
    /// A message returning an object it does not hand over (+0) autoreleases
    /// it. With no pool in place that object leaks, and the runtime says so on
    /// stderr (`autoreleased with no pool in place - just leaking`). One pool
    /// around the program makes every such object live until exit. Draining
    /// once per host task is the run-loop host's job, which a Cocoa
    /// application gets from `NSApplication` and a command-line one gets when
    /// the CF host lands.
    pub autorelease_pool: bool,
}

/// The `main` a standalone program is linked with.
#[must_use]
pub fn main_for(shape: MainShape) -> String {
    let MainShape {
        initializes,
        waits,
        host,
        autorelease_pool,
    } = shape;
    let run = host.run();
    // Platform adapters attach to an existing loop. A program driving libuv
    // itself asks for the default loop only when it first schedules work.
    let loop_argument = if host == LoopHost::Libuv {
        "NULL"
    } else {
        "uv_default_loop()"
    };
    // The adapter attaches after libuv is installed and before module
    // evaluation, which is where a program starts the platform's loop, and
    // makes a callback returning to that loop a checkpoint. The flag must
    // never change once evaluation starts.
    let (include, attach, detach) = match host.prefix() {
        Some(prefix) => (
            format!("#include \"{prefix}.h\"\n"),
            format!("    {prefix}_attach();\n    nts_checkpoint_after_callbacks(true);\n"),
            format!("    {prefix}_detach();\n"),
        ),
        None => (String::new(), String::new(), String::new()),
    };
    let declare = if initializes {
        "/* Emitted only when the program has top-level code to evaluate. */\nvoid module__init(void);\n\n"
    } else {
        ""
    };
    let (waits_declare, unsettled, status) = if waits {
        (
            "/* Emitted only when a module awaits at its top level: whether one still\n * waits, naming it on stderr. */\nbool module__unsettled(void);\n\n",
            "    int status = module__unsettled() ? 13 : 0;\n",
            "status",
        )
    } else {
        ("", "", "0")
    };
    // Declared rather than included: libobjc exports these and no public
    // header declares them. They are the calls clang's `@autoreleasepool` makes.
    let (pool_declare, push, pop) = if autorelease_pool {
        (
            "void *objc_autoreleasePoolPush(void);\nvoid objc_autoreleasePoolPop(void *__nts_pool);\n\n",
            "    void *__nts_autorelease_pool = objc_autoreleasePoolPush();\n",
            "    objc_autoreleasePoolPop(__nts_autorelease_pool);\n",
        )
    } else {
        ("", "", "")
    };
    let evaluate = if initializes {
        "    module__init();\n    /* Module evaluation is itself a job, so what it queued is drained\n     * here rather than at the first thing the loop runs. */\n    nts_enter();\n    nts_leave();\n"
    } else {
        "    /* No top-level code, so nothing to evaluate. */\n"
    };
    format!(
        "/* Before any header: libuv's Unix header names POSIX types that a\n\
         \x20* strict `-std=c11` translation unit cannot see, and a feature-test\n\
         \x20* macro set after the first system header has no effect. */\n\
         #if defined(__linux__) && !defined(_GNU_SOURCE)\n\
         #define _GNU_SOURCE\n\
         #endif\n\
         \n\
         #include \"nts_runtime.h\"\n\
         #include \"nts_uv_host.h\"\n\
         {include}\
         \n\
         {declare}\
         {waits_declare}\
         {pool_declare}\
         /* `wmain` on Windows, node's own entry there: the C runtime's wide\n\
         \x20* `argv`, where the narrow one is in the ANSI code page. The link\n\
         \x20* passes `-municode` so the runtime starts it. */\n\
         #if defined(_WIN32)\n\
         int wmain(int argc, wchar_t **argv) {{\n\
         #else\n\
         int main(int argc, char **argv) {{\n\
         #endif\n\
         \x20   nts_process_start();\n\
         \x20   /* `process.argv`'s source: node's single-executable rule, in\n\
         \x20    * `nts_command_line_capture`. */\n\
         \x20   nts_command_line_capture(argc, argv);\n\
         {push}\
         \x20   nts_uv_host_install({loop_argument});\n\
         {attach}\
         {evaluate}\
         \x20   /* Until nothing is runnable, no timer is pending, and no\n\
         \x20    * foreign completion is in flight. */\n\
         \x20   {run};\n\
         {unsettled}\
         {detach}\
         \x20   /* Closes every handle and drops whatever is still queued: a\n\
         \x20    * task owns a reference, and the contract is that whoever\n\
         \x20    * holds it either runs it or gives it back. */\n\
         \x20   nts_uv_host_shutdown();\n\
         {pop}\
         \x20   return {status};\n\
         }}\n"
    )
}
