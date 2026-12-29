// What a tool's result depends on, by content: the files it reads, the tool
// itself and its flags. `artifact-reuse.ts` keys a stored result on it.
import {infrastructureProbe,type InfrastructureProbe} from "./infrastructure-probe.ts";
import { vmToolFlags } from "../jvm/vm-flags.ts";
import { createHash, randomUUID } from "node:crypto";
import { existsSync, linkSync, mkdirSync, readFileSync, readdirSync, realpathSync, rmSync, statSync, writeFileSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";

type File = { name: string; path: string };
export type Inputs = { files: File[]; values?: unknown };
const canonical = (value: any): any => Array.isArray(value) ? value.map(canonical)
  : value && typeof value === "object" ? Object.fromEntries(Object.keys(value).sort().map(k => [k, canonical(value[k])]))
  : value ?? null;
export const canonicalJson = (value: unknown) => JSON.stringify(canonical(value));
const json = canonicalJson;
const digest = (value: string | Uint8Array) => createHash("sha256").update(value).digest("hex");
export const fileDigest = (path: string) => digest(readFileSync(path));

const jdkDigests = new Map<string, unknown>();
/** Hash the JDK payload once per run, with file identity checked on every use.
 * A launcher/version alone misses an in-place modules or VM update. */
export function jdkIdentity(home: string, env: NodeJS.ProcessEnv = process.env): unknown {
  const files = ["release", "lib/modules"];
  for (const native of ["lib/server/libjvm.so", "lib/server/libjvm.dylib", "bin/server/jvm.dll"]) {
    if (existsSync(join(home, native))) files.push(native);
  }
  const stamps = () => files.map(name => {
    const s = statSync(join(home, name), { bigint: true });
    if (!s.isFile()) throw new Error(`non-regular JDK input: ${name}`);
    return [name, String(s.dev), String(s.ino), String(s.size), String(s.mtimeNs), String(s.ctimeNs)];
  });
  const before = json(stamps()), key = digest(json({ home: realpathSync(home), before }));
  if (jdkDigests.has(key)) return jdkDigests.get(key);
  const saved = env.NTS_GATE_RUN_DIR ? join(env.NTS_GATE_RUN_DIR, "share/jdk-identities", `${key}.json`) : null;
  if (saved) {
    try {
      const value = JSON.parse(readFileSync(saved, "utf8"));
      if (value.key === key && json(Object.keys(value.files).sort()) === json([...files].sort())
        && Object.values(value.files).every(hash => typeof hash === "string" && /^[a-f0-9]{64}$/.test(hash))) {
        jdkDigests.set(key, value.files); return value.files;
      }
    } catch { /* Missing or corrupt identity: hash the installed files. */ }
  }
  const value = Object.fromEntries(files.map(name => [name, fileDigest(join(home, name))]));
  if (json(stamps()) !== before) throw new Error("JDK changed while hashing its payload");
  if (saved) publish(saved, { key, files: value });
  jdkDigests.set(key, value);
  return value;
}

export function artifactFiles(root: string, prefix = "artifact"): File[] {
  const files: File[] = [];
  function walk(path: string, name: string) {
    for (const entry of readdirSync(path, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
      if (entry.isDirectory()) walk(join(path, entry.name), `${name}/${entry.name}`);
      else if (entry.isFile()) files.push({ name: `${name}/${entry.name}`, path: join(path, entry.name) });
      else throw new Error(`non-regular artifact: ${join(path, entry.name)}`);
    }
  }
  walk(root, prefix);
  return files;
}

/** One key for a kind of result over the bytes it was made from. */
export function artifactKey(kind: string, input: Inputs): string {
  const files = input.files.map(f => ({ name: f.name, sha256: fileDigest(f.path) })).sort((a, b) => a.name.localeCompare(b.name));
  if (new Set(files.map(f => f.name)).size !== files.length) throw new Error("duplicate artifact input name");
  return digest(json({ version: 1, kind, files, values: input.values }));
}

/** Write a value once: the first complete writer of a path keeps it. */
export function publish(path: string, value: unknown): boolean {
  mkdirSync(dirname(path), { recursive: true });
  const temporary = `${path}.${process.pid}.${randomUUID()}.tmp`;
  try {
    writeFileSync(temporary, json(value), { flag: "wx" });
    try { linkSync(temporary, path); return true; }
    catch (e) { if ((e as NodeJS.ErrnoException).code !== "EEXIST") throw e; return false; }
  } finally { rmSync(temporary, { force: true }); }
}

// Cache version discovery within this run only, keyed by the tool's own bytes
// and relevant environment. Artifact/result keys also include this identity.
export function toolIdentity(command: string, childEnvironment?: NodeJS.ProcessEnv, probe:InfrastructureProbe=infrastructureProbe): unknown {
  const located = command.includes("/") ? resolve(command) : probe({purpose:"locate tool "+command,command:"sh",args:["-c", 'command -v "$1"', "sh", command],env:childEnvironment}).stdout.trim();
  if (!located) throw new Error(`tool not found: ${command}`);
  const executable = realpathSync(located);
  const environment = childEnvironment ?? Object.fromEntries(["LANG", "LC_ALL", "TZ", "JAVA_HOME", "JAVA_TOOL_OPTIONS", "JDK_JAVA_OPTIONS", "_JAVA_OPTIONS", "LD_LIBRARY_PATH", "LD_PRELOAD", "NODE_OPTIONS"].map(k => [k, process.env[k] ?? null]));
  const jdkTool = ["java", "javac", "javap", "jar", "jmod", "jdeps", "javadoc", "jlink", "keytool"].includes(basename(command).replace(/\.exe$/, ""));
  const identity = { executable_sha256: fileDigest(executable), environment, vm_flags: vmToolFlags(command),
    ...(jdkTool ? { jdk: jdkIdentity(dirname(dirname(executable))) } : {}) };
  const versionKey = digest(json(identity));
  const saved = process.env.NTS_GATE_RUN_DIR ? join(process.env.NTS_GATE_RUN_DIR, "share/tool-identities", `${versionKey}.json`) : null;
  if (saved) { try { return JSON.parse(readFileSync(saved, "utf8")); } catch { /* Discover below. */ } }
  const version = probe({purpose:"identify tool "+command,command:executable,args:[...vmToolFlags(command),"--version"],env:childEnvironment});
  const value = { ...identity, version: version.stdout + version.stderr };
  if (saved) publish(saved, value);
  return value;
}
