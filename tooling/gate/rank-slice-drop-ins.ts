import { readFileSync } from "node:fs";
import { homedir, userInfo } from "node:os";
import { join } from "node:path";

export type RankMemoryLowDropIn = { layer: "persistent" | "runtime"; path: string; value: string };

/** Read both control layers. The manager's DropInPaths can hide a runtime file
 * whose name also exists in the persistent layer. */
export function rankMemoryLowDropIns(unit: string, env: NodeJS.ProcessEnv = process.env): RankMemoryLowDropIn[] {
  const config = env.XDG_CONFIG_HOME || join(homedir(), ".config");
  const runtime = env.XDG_RUNTIME_DIR || join("/run/user", String(userInfo().uid));
  const layers = { persistent: config, runtime } as const;
  const dropIns: RankMemoryLowDropIn[] = [];
  for (const layer of ["persistent", "runtime"] as const) {
    const path = join(layers[layer], "systemd/user.control", `${unit}.d`, "50-MemoryLow.conf");
    try {
      const source = readFileSync(path, "utf8");
      const value = /^MemoryLow=(.*)$/m.exec(source)?.[1]?.trim();
      if (value === undefined) throw new Error(`MemoryLow assignment missing in ${layer} drop-in ${path}`);
      dropIns.push({ layer, path, value });
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
    }
  }
  return dropIns;
}
