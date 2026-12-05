// **Brownfield: an existing CMake/C++ program links us.**
//
// The one with no package manager, which makes it the honest floor. There is no
// resolver to consume and nothing to publish to: a consumer finds the library
// through `pkg-config`, a CMake config package, or a hard-coded path.
//
// What a shared library owes its consumer here, none of which an app needs:
//   - a **versioned soname** (`libacme.so.0`), so an ABI break is a link error
//     rather than a crash;
//   - **symbol visibility** -- everything not exported hidden, or our internals
//     collide with theirs at load;
//   - an installable **header**, which is the C equivalent of an export list;
//   - and a `.pc` file, because that is how the search actually happens.
import { defineConfig, library, target } from "@nts/config";

export default defineConfig({
  tsconfig: "./tsconfig.json",
  products: {
    sdk: library.native({
      // Baseline CPU: this library is loaded into someone else's application,
      // and should run wherever that application already does. Built for
      // x86-64-v3, the default, it would stop at load on an older CPU with a
      // sentence saying why -- and, loaded into a host, it would stop the
      // host. The gtk target, because `@workspace/notifications` links
      // libnotify and with it GLib: its callbacks return to GLib's loop, and
      // under the native profile the build refuses the link (NTS1104).
      targets: [target.gtk({ cpu: "baseline" })],
      entry: "./nts/sdk.ts",
      soname: "libacme.so.0",
      header: "acme.h",

      // Exports use `<prefix>_<C name>`. C has one flat namespace per process,
      // so `remember` from two libraries is a silent interposition at load
      // rather than a link error -- the hazard the comment above named and no
      // field could express. `src/main.cpp` calls `acme_remember`; shared
      // library prefix emission is pending #1005.
      prefix: "acme",

      // No export list. The ABI is what `nts/sdk.ts` exports, and `dumpState`
      // -- which the app's own tests use -- lives in `nts/internal.ts` where the
      // entry does not re-export it. That used to be an `exports: ["remember",
      // "notify"]` here, restating the entry to subtract one name from it.
    }),

    // Publish the same source as an archive under the same intended C namespace.
    // The archive applies the prefix now; shared-library emission follows #1005.
    sdkStatic: library.staticNative({
      targets: [target.gtk()],
      entry: "./nts/sdk.ts",
      header: "acme.h",
      prefix: "acme",
    }),
  },
  // An `add_custom_command` plus a generated CMake config package, so a
  // consumer writes `find_package(Acme)` rather than a path.
  integrate: ["cmake"],
});
