/**
 * Compilation targets, composed rather than selected from presets.
 *
 * **`id` is the load-bearing field.** It names the platform type surface a
 * program typechecks against (`@nts/platform-android-29`), it is part of the
 * cache key for any binding generated for that target, and it is what a
 * `targets: [...]` list intersects over. Two targets with the same `id` are the
 * same target; `os` and `arch` alone cannot say that, because `android-29` and
 * `android-33` share both.
 *
 * ## The surface is not the deployment floor
 *
 * These were one field and the audit caught it as a spelling difference, which
 * is what a conflated fact looks like from outside. `target.ios({
 * minimumVersion: "17.0" })` produced the id `ios-17.0`, every package declared
 * `"ios-17"`, and the two never intersected -- so the configuration check those
 * packages exist to demand would have rejected every iOS app in the fixture, on
 * a string compare, for a version they agree about.
 *
 * Making the id drop the minor would have fixed the symptom. The cause is that
 * **the SDK you compile against and the oldest OS you run on are different
 * numbers on every platform here**: Xcode builds against the iOS 18 SDK with a
 * deployment target of 15.0, and Gradle pairs `compileSdk` with a lower
 * `minSdk`. The surface belongs to the id because that is what the types come
 * from; the floor belongs to `minimumVersion` because that is what the linker
 * and the manifest are told. So both are accepted, and the second defaults to
 * the first.
 */

// The package is read by node, at build-planning time, and only there: a
// config is evaluated, never compiled into a program (tests/programs/library's
// tsconfig.json says why). So node's types are this module's to name.
/// <reference types="node" />
import { fileURLToPath } from "node:url";
import type { ProfileId } from "./profiles.ts";

/** Backends a target can name. */
export type Backend = "c" | "llvm" | "jvm";

/**
 * Backends that produce a native object. `Backend` minus the JVM, and a real
 * distinction rather than a convenience: `target.linux({ backend: "jvm" })`
 * typechecked and produced the id `linux-gnu`, which names a libc type surface
 * a program on the JVM does not have. A desktop JVM target is `target.jvm`.
 */
export type NativeBackend = Exclude<Backend, "jvm">;

/** The platform families a target can name. One spelling each. */
export type Os = "linux" | "macos" | "windows" | "ios" | "android" | "jvm";

/**
 * Architectures a native target can be built for.
 *
 * `wasm32` was here and is gone: no backend emits it, no target constructor
 * could produce it, and it was reachable only as `target.linux({ arch:
 * "wasm32" })`, which is not a thing. It comes back with a target.
 */
export type Arch = "x86_64" | "aarch64" | "armv7";

/**
 * The stable name of a target: the platform **type surface**.
 *
 * A **package** declares support in ids -- `"android-29"` -- because it is
 * making a claim, not composing a build. A **product** carries constructed
 * `Target`s, because it is the thing being built. The id is the bridge: it names
 * the prelude package, keys the cache, and is what a target set intersects over.
 *
 * Spelled as a pattern rather than `string` for the same reason it is spelled at
 * all. The two sides of that bridge are written in different files by different
 * people, and `string` accepts `"andriod-29"`, `"linux"` and `"ios-17.0"`
 * equally. A pattern does not catch a wrong *number*, which is why the
 * constructors below derive theirs rather than taking one.
 */
export type TargetId =
  | `android-${number}`
  | `java-${number}`
  | `ios-${number}`
  | `macos-${number}`
  | `node-api-${number}`
  | "linux-gnu"
  | "linux-musl"
  | "windows";

/** A resolved compilation target. */
export interface Target {
  /** Stable name of the type surface: the prelude package, the cache key. */
  readonly id: TargetId;
  /**
   * The platform family, in one vocabulary.
   *
   * **`macos` and `windows`, not `darwin` and `win32`.** `target.node` took a
   * free `string` and `apps/node-brownfield` spelled its machines npm's way,
   * so the same field held two vocabularies depending on which constructor a
   * config used -- and anything reading it had to know both, or silently work
   * for some targets and not others. Cross-compilation was where that bit:
   * `win32` matched no platform, so a Windows addon reported "no cross
   * compiler configured for that pair" about a pair that is ordinary.
   */
  readonly os: Os;
  readonly arch?: Arch;
  readonly backend: Backend;
  /**
   * Oldest platform version the artifact runs on, where the platform has one.
   *
   * Not the same number as the id's. The id is what the program typechecks
   * against and this is what it is allowed to assume at run time.
   */
  readonly minimumVersion?: string;
  /**
   * Declarations every program for this target is typed against besides its
   * own files, as absolute paths: what the target brings rather than what a
   * project's config should have to list. `target.chromium()`'s DOM.
   */
  readonly surface?: readonly string[];
  /**
   * Directories of C the artifact links besides its packages' `native`
   * sources, as absolute paths: the native half of `surface`.
   */
  readonly native?: readonly string[];
  /**
   * The CPU an x86-64 artifact is built for. Absent, it is x86-64-v3 -- AVX2,
   * BMI2 and FMA: Intel from Haswell (2013), AMD from Zen (2017) -- and the
   * program says so, by name, on an older CPU instead of crashing. `"baseline"`
   * builds for every x86-64 CPU, at the speed the vector instructions bought.
   * Other architectures take their own baseline either way.
   */
  readonly cpu?: "baseline";
  /**
   * The provider profile a build for this target resolves its builtins and
   * host capabilities under (`docs/foundations/builtins.md`, "Profiles"): one
   * per target, set by its constructor. `target.linux()` and `target.gtk()`
   * share an id, an OS and a type surface; they differ in the profile, which
   * pins `host:loop` to libuv for one and to GLib's main loop for the other.
   */
  readonly profile: ProfileId;
}

/** `"17.0"` and `"17"` name one SDK. The id takes the major. */
/**
 * The backend a native target gets when the config does not name one.
 *
 * **`c`, because it is the one that produces an artifact.** This was `llvm`,
 * and the llvm lane renders to stdout -- its slice is scalar and there is no
 * runtime to place beside it -- so every native target that did not say
 * `backend: "c"` out loud refused at build time. `tests/programs/library` carries a
 * comment about having to say it, which is the shape of a default that does not
 * work: the workaround gets written down instead of the default getting fixed.
 * `target.windows()`, `ios()` and `macos()` did not even take the option, so a
 * Windows or Apple product could not be built at all.
 *
 * **It was also two answers to one question.** `app.linux({ backend })`
 * defaulted to `c` and `target.linux()` to `llvm`, so the same omission meant
 * different things depending on which constructor a config happened to use.
 * Both now read this.
 *
 * Absent is not an error, and a default that refuses is one. When the llvm lane
 * grows an `--out`, this moves and nothing else has to.
 */
const NATIVE_DEFAULT: NativeBackend = "c";

const major = (version: string): number => Number.parseInt(version, 10);

/**
 * A file of this repository's runtime, as an absolute path: read from this
 * module's own location, `tooling/config/src`, which is where the runtime is
 * found for as long as the two ship together.
 */
const runtimeFile = (path: string): string => fileURLToPath(new URL(`../../../runtime/${path}`, import.meta.url));

/**
 * Target constructors.
 *
 * Each takes only what its platform actually has. `minSdk` is an Android fact
 * and `minimumVersion` is an Apple one; a single flat constructor would accept
 * both for either and mean neither.
 */
export const target = {
  /**
   * Android. `compileSdk` is the `android.jar` bound against and `minSdk` is the
   * manifest floor; Gradle keeps them apart and so does this.
   */
  android: (o: {
    readonly minSdk: number;
    readonly compileSdk?: number;
    readonly arch?: Arch;
  }): Target => ({
    id: `android-${o.compileSdk ?? o.minSdk}`,
    os: "android",
    arch: o.arch ?? "aarch64",
    backend: "jvm",
    minimumVersion: String(o.minSdk),
    profile: "android",
  }),

  /** Desktop JVM. `release` is the `javac --release` level, and the default is
   *  8 because that is what `runtime/jvm/build.sh` builds the runtime jar at. */
  jvm: (o: { readonly release?: number } = {}): Target => ({
    id: `java-${o.release ?? 8}`,
    os: "jvm",
    backend: "jvm",
    minimumVersion: String(o.release ?? 8),
    profile: "jvm",
  }),

  /** iOS. `sdk` is the SDK major; it defaults to the deployment target's. */
  ios: (o: {
    readonly minimumVersion: string;
    readonly sdk?: number;
    readonly arch?: Arch;
    readonly backend?: NativeBackend;
  }): Target => ({
    id: `ios-${o.sdk ?? major(o.minimumVersion)}`,
    os: "ios",
    arch: o.arch ?? "aarch64",
    backend: o.backend ?? NATIVE_DEFAULT,
    minimumVersion: o.minimumVersion,
    profile: "macos",
  }),

  macos: (o: {
    readonly minimumVersion: string;
    readonly sdk?: number;
    readonly arch?: Arch;
    readonly backend?: NativeBackend;
  }): Target => ({
    id: `macos-${o.sdk ?? major(o.minimumVersion)}`,
    os: "macos",
    arch: o.arch ?? "aarch64",
    backend: o.backend ?? NATIVE_DEFAULT,
    minimumVersion: o.minimumVersion,
    profile: "macos",
  }),

  linux: (
    o: { readonly arch?: Arch; readonly backend?: NativeBackend; readonly cpu?: "baseline"; readonly libc?: "gnu" | "musl" } = {},
  ): Target => ({
    id: `linux-${o.libc ?? "gnu"}`,
    os: "linux",
    arch: o.arch ?? "x86_64",
    backend: o.backend ?? NATIVE_DEFAULT,
    ...(o.cpu === undefined ? {} : { cpu: o.cpu }),
    profile: "native",
  }),

  /**
   * A Linux program whose loop is GLib's: a GTK or GIO application that runs
   * `g_application_run` (or any GLib main loop) from module evaluation. The
   * same machine, id and type surface as `target.linux()`; its profile pins
   * `host:loop` to GLib, so libuv attaches to GLib's default main context and
   * a callback returning to it is a checkpoint. A program that links GLib
   * under any other profile is refused (NTS1104), since nothing would turn
   * its loop.
   */
  gtk: (
    o: { readonly arch?: Arch; readonly backend?: NativeBackend; readonly cpu?: "baseline" } = {},
  ): Target => ({ ...target.linux(o), profile: "gtk" }),

  /**
   * A program run in Chromium's renderer by the app host
   * (`runtime/chromium`): typed against the DOM -- `lib.dom.d.ts`, bound to
   * `nts:dom` by delegation (`runtime/chromium/docs/lib-dom.md`) -- and libc,
   * and linking the DOM's native half.
   *
   * **A Linux target, id and all**, because the machine is: a package that
   * claims `linux-gnu` is one this program can use, and an id of its own would
   * have matched no claim. What Chromium adds is files, not a platform, so it
   * is `surface` and `native` on a Linux target. It shares that target's
   * output directory, so a product builds one or the other.
   */
  chromium: (o: { readonly arch?: Arch; readonly backend?: NativeBackend } = {}): Target => ({
    ...target.linux(o),
    surface: [
      runtimeFile("chromium/dom/types/dom-idl.d.ts"),
      runtimeFile("chromium/dom/types/dom-abi.d.ts"),
      runtimeFile("chromium/dom/types/lib-dom-bindings.d.ts"),
      runtimeFile("native/libc.d.ts"),
    ],
    native: [runtimeFile("chromium/dom/abi")],
    profile: "chromium",
  }),

  windows: (
    o: { readonly arch?: Arch; readonly backend?: NativeBackend } = {},
  ): Target => ({
    id: "windows",
    os: "windows",
    arch: o.arch ?? "x86_64",
    backend: o.backend ?? NATIVE_DEFAULT,
    profile: "windows",
  }),

  /**
   * A Node addon. The only target whose artifact is a library to its host.
   *
   * **The Node-API version is the surface, so it is the id.** That is the whole
   * point of targeting N-API: one binary keeps working across Node majors
   * because the ABI is versioned, and the version decides which functions exist
   * -- which is what a type surface is. `os` and `arch` are the machine, and
   * several of them share one id, because a darwin-arm64 addon and a linux-x64
   * addon typecheck against exactly the same thing.
   */
  node: (o: {
    readonly apiVersion?: number;
    readonly os?: Os;
    readonly arch?: Arch;
  } = {}): Target => ({
    id: `node-api-${o.apiVersion ?? 8}`,
    os: o.os ?? "linux",
    arch: o.arch ?? "x86_64",
    backend: "c",
    profile: "node-addon",
  }),
} as const;
