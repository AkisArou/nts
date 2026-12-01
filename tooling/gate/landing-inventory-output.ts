import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { durableBytes, durableRecord } from "./durable-record.ts";

export const INVENTORY_POLICY = "NTS_LANDING_INVENTORY_POLICY";
export const INVENTORY_STEPS = ["tooling-types"] as const;
export const INVENTORY_POLICY_STEPS = "steps";
export type InventoryStep = "gate-inputs" | typeof INVENTORY_STEPS[number];
export type InventoryPolicy = {
  [INVENTORY_POLICY_STEPS]?: readonly InventoryStep[];
  baseline: Partial<Record<InventoryStep, string>>;
  pendingTypes?: readonly string[];
  emit: boolean;
  observe?: true;
  unavailableRevert?: string;
};

export function inventoryPolicy(step: InventoryStep, env = process.env): InventoryPolicy | undefined {
  if (env.NTS_GATE_STEP !== step) return undefined;
  const path = env[INVENTORY_POLICY];
  if (path === undefined) return undefined;
  const policy = JSON.parse(readFileSync(path, "utf8")) as InventoryPolicy;
  const scope = policy[INVENTORY_POLICY_STEPS];
  return scope === undefined || scope.includes(step) ? policy : undefined;
}

export const inventoryDigest = (bytes: string | Buffer): string => createHash("sha256").update(bytes).digest("hex");
const outputPath = (run: string, step: InventoryStep) => join(run, "inventories", step + ".json");

export function emitInventory(step: InventoryStep, body: string, env = process.env): void {
  const run = env.NTS_GATE_RUN_DIR;
  if (!run) throw Error(`${step}: inventory output requires a gate run directory`);
  const path = outputPath(run, step);
  durableBytes(path, body);
  durableRecord(path + ".sha256", inventoryDigest(body));
}

export function checkedInventoryOutput(run: string, step: InventoryStep): { body: string; digest: string } {
  const path = outputPath(run, step);
  const bytes = readFileSync(path);
  const body = bytes.toString("utf8");
  const digest = inventoryDigest(bytes);
  if (JSON.parse(readFileSync(path + ".sha256", "utf8")) !== digest || !bytes.equals(Buffer.from(body)))
    throw Error(`${step}: validated inventory SHA-256 differs from ${path}`);
  return { body, digest };
}
