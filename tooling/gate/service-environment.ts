// The host variables the machine's two standing services run with. A service
// is started by whichever shell and tree needs it, so its starter's variables
// are not the machine's, and two services that kept their starters' variables
// had verdict contracts that differed. `unit.ts --install` records the
// variables once, and each service takes that record itself as it starts:
// its own code runs from main or `verified`, whatever started it. Installing
// again records them again.
import {readFileSync} from "node:fs";
import {join} from "node:path";
import {durableRecord} from "./durable-record.ts";
import {HOST_CAPABILITIES, hostEnvironment} from "./host-environment.ts";
import {hostInfrastructure} from "./host-infrastructure.ts";

/** Kept in the landing check's folder, beside the queue its service drains. */
export const serviceEnvironmentFile = (landingHome: string): string => join(landingHome, "service-environment.json");

export function recordServiceEnvironment(landingHome: string, env: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  const variables = hostEnvironment(env);
  durableRecord(serviceEnvironmentFile(landingHome), { version: 1, variables });
  return variables;
}

/**
 * Give `env`, a starting service's own environment, exactly the recorded host
 * variables: a value it holds is replaced, and a host variable the record
 * lacks is removed. The user-manager connection stays the one it was started
 * with. A missing or damaged record is refused by name: verdicts made under
 * other variables are never reused, and nothing says so.
 */
export function adoptServiceEnvironment(landingHome: string, env: NodeJS.ProcessEnv): void {
  const recorded = { ...recordedVariables(serviceEnvironmentFile(landingHome)), ...hostInfrastructure(env) };
  for (const name of HOST_CAPABILITIES) if (!(name in recorded)) delete env[name];
  Object.assign(env, recorded);
}

function recordedVariables(file: string): NodeJS.ProcessEnv {
  const refusal = (why: string) =>
    Error(`${file} ${why}; run node tooling/full-check/unit.ts --install to record this machine's host variables`);
  let record: unknown;
  try { record = JSON.parse(readFileSync(file, "utf8")); }
  catch (error) { throw refusal(`cannot be read (${error instanceof Error ? error.message : String(error)})`); }
  const variables = record && typeof record === "object" && "variables" in record ? record.variables : null;
  if (!variables || typeof variables !== "object" || Object.values(variables).some(value => typeof value !== "string")) {
    throw refusal("holds no recorded variables");
  }
  return hostEnvironment(variables as NodeJS.ProcessEnv);
}
