// The host variables the machine's two standing services start with. The full
// check's units are installed from one shell, and the landing service is started
// by whichever shell submits a commit, so each used to hold what its own shell
// held and their verdict contracts differed. `unit.ts --install` records the
// variables once; both services start with that record, whatever shell starts
// them. Installing again records them again.
import {existsSync, readFileSync} from "node:fs";
import {join} from "node:path";
import {durableRecord} from "./durable-record.ts";
import {hostEnvironment} from "./host-environment.ts";
import {hostInfrastructure} from "./host-infrastructure.ts";

/** Kept in the landing check's folder, whose service reads it at every start. */
export const serviceEnvironmentFile = (landingHome: string): string => join(landingHome, "service-environment.json");

export function recordServiceEnvironment(landingHome: string, env: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  const variables = hostEnvironment(env);
  durableRecord(serviceEnvironmentFile(landingHome), { version: 1, variables });
  return variables;
}

/**
 * The recorded variables, with the starting shell's own user-manager
 * connection. A machine without a record has no installed full check to agree
 * with, and gives the starting shell's variables. A damaged record is refused:
 * falling back would bring the difference back unseen.
 */
export function serviceEnvironment(landingHome: string, env: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  const file = serviceEnvironmentFile(landingHome);
  if (!existsSync(file)) return hostEnvironment(env);
  const record: unknown = JSON.parse(readFileSync(file, "utf8"));
  const variables = record && typeof record === "object" && "variables" in record ? record.variables : null;
  if (!variables || typeof variables !== "object" || Object.values(variables).some(value => typeof value !== "string")) {
    throw Error(`${file} holds no recorded variables; run node tooling/full-check/unit.ts --install again`);
  }
  return { ...hostEnvironment(variables as NodeJS.ProcessEnv), ...hostInfrastructure(env) };
}
