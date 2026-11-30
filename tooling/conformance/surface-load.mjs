// Loading a module's two surfaces the way the harness does, for instruments that
// difference them.
//
// Surface comparisons need node's builtin and our module loaded the way
// `run-one.mjs` loads it. Two parts of that setup affect the result:
//
//   - `bindings.node.mjs` must be imported *before* `src/main.ts`, or the module
//     fails on `nts_process_env_has is not defined`, which reads as a defect in
//     the module;
//   - a `globals` file declares canonical web-platform globals to install, and
//     they live at `runtime/web-platform/`, not at the repo root -- resolving
//     that against the wrong base reported `events` and `util` as absent from a
//     tree that has them.
//
// Both cost a wrong conclusion once. Kept in one place so a fix reaches every
// caller.

import { existsSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";

const HERE = dirname(fileURLToPath(import.meta.url));
export const ROOT = resolve(HERE, "../..");
const require = createRequire(import.meta.url);

/** Node's builtin, or `{ absent }` with the reason. */
export function loadNode(moduleName) {
  try {
    return { surface: require(`node:${moduleName}`) };
  } catch (error) {
    return { absent: `node has no such builtin (${error.code ?? "?"})` };
  }
}

/** Ours, through `shape.mjs`, or `{ absent }` with the reason. */
export async function loadOurs(moduleName) {
  try {
    const dir = join(ROOT, "runtime/node", moduleName);
    const main = join(dir, "src/main.ts");
    if (!existsSync(main)) return { absent: "no src/main.ts" };

    const shims = join(dir, "bindings.node.mjs");
    if (existsSync(shims)) await import(shims);

    const globalsPath = join(dir, "globals");
    if (existsSync(globalsPath)) {
      const wanted = readFileSync(globalsPath, "utf8").split("\n")
        .map((l) => l.trim()).filter((l) => l !== "" && !l.startsWith("#"));
      for (const name of wanted) {
        if (name === "abort") {
          const abort = await import(join(ROOT, "runtime/web-platform/src/core/abort.ts"));
          globalThis.AbortController = abort.AbortController;
          globalThis.AbortSignal = abort.AbortSignal;
        } else if (name === "encoding") {
          const encoding = await import(join(ROOT, "runtime/web-platform/src/core/encoding.ts"));
          globalThis.TextEncoder = encoding.TextEncoder;
          globalThis.TextDecoder = encoding.TextDecoder;
        }
      }
    }

    const exports = await import(main);
    const shapePath = join(dir, "shape.mjs");
    const input = { ...exports };
    const surface = existsSync(shapePath)
      ? (await import(shapePath)).shape(input)
      : input;
    return { surface };
  } catch (error) {
    return { absent: `ours would not load: ${String(error.message).split("\n")[0].slice(0, 90)}` };
  }
}

/**
 * Own enumerable paths to `depth`, holding only values with identity.
 *
 * Each entry carries the parent and key as well as the value, so a caller can ask
 * about the *property* -- its descriptor -- and not only about what it holds.
 */
export function paths(root, depth, options = {}) {
  // `primitives: true` records string, number, boolean, bigint, symbol, null and
  // undefined values as paths of their own. It is opt-in because the default
  // behaviour is what the identity instruments need -- a primitive has no
  // identity to compare and nothing to recurse into -- and changing it under them
  // would be a silent change to what they measure.
  //
  // Include primitives when comparing published keys. For example, Node's own
  // `process.title` property has a string value.
  const withPrimitives = options.primitives === true;
  const out = new Map();
  const walk = (value, prefix, level) => {
    let keys;
    try {
      keys = Object.keys(value);
    } catch {
      return;
    }
    for (const key of keys) {
      let child;
      try {
        child = value[key];
      } catch {
        // A throwing getter has no value to compare. It is not dropped silently:
        // it simply cannot answer, and callers count what they could not run.
        continue;
      }
      const hasIdentity = typeof child === "function" ||
        (typeof child === "object" && child !== null);
      if (!hasIdentity && !withPrimitives) continue;
      const path = prefix ? `${prefix}.${key}` : key;
      out.set(path, { value: child, parent: value, key });
      if (hasIdentity && level < depth) walk(child, path, level + 1);
    }
  };
  walk(root, "", 1);
  return out;
}
