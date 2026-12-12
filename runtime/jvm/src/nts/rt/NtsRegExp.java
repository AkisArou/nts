package nts.rt;

/**
 * A `RegExp`'s storage on this lane.
 *
 * <p>The `NtsRegExp` struct in `nts_runtime.h` holds a compiled matcher and a
 * `lastIndex`. Those matchers are generated at compile time for C and LLVM
 * (builtins.md, decision 5); this backend does not run them yet, so nothing
 * constructs one here, and a body that builds or tests a RegExp declines by
 * name. The class is what lets a field, a parameter or a return hold a RegExp,
 * so that the class around it is written and a declined body keeps a stub its
 * callers link to.
 */
public final class NtsRegExp {
    private NtsRegExp() {}
}
