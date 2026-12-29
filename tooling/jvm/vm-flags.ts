// The shared test/build JVM policy; application launchers keep their own flags.
import { readFileSync } from "node:fs";
import { basename } from "node:path";
export const VM_FLAGS = readFileSync(new URL("../../runtime/jvm/test-vm-flags.txt", import.meta.url), "utf8").trim().split(/\s+/);
/** What the tools compile and list is small: the optimising compiler never pays for itself (compiler/jvm-emitter/src/toolchain.rs). */
export const SHORT_LIVED_FLAGS: readonly string[] = ["-XX:TieredStopAtLevel=1"];
export function vmToolFlags(program: string): string[] {
  const tool = basename(program).replace(/\.(exe|bat)$/, "");
  if (tool === "java") return [...VM_FLAGS];
  if (["javac", "javap"].includes(tool)) return [...VM_FLAGS, ...SHORT_LIVED_FLAGS].map(flag => `-J${flag}`);
  if (["jar", "jmod", "jdeps", "javadoc", "jlink", "keytool"].includes(tool)) return VM_FLAGS.map(flag => `-J${flag}`);
  // Android scripts prepend the JVM dash; JDK launchers forward it verbatim.
  if (["d8", "r8", "apksigner"].includes(tool)) return VM_FLAGS.map(flag => `-J${flag.replace(/^-/, "")}`);
  return [];
}
