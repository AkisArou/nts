// Fixed catalogue roles for shell and Java-source consumers.
import assert from "node:assert/strict";
import {runAsCommand} from "../differential/command-entry/main.ts";
import names from "../../compiler/codegen/jvm/generated-members.json" with {type: "json"};

const fixed: Readonly<Record<string, string>> = names.fixed;

export function writeMemberName([role, ...extra]: readonly string[], write: (text: string) => void): void {
  const member = role && Object.hasOwn(fixed, role) ? fixed[role] : undefined;
  assert(extra.length === 0 && typeof member === "string",
    "usage: member-name.ts <fixed catalogue role>");
  write(member + "\n");
}

runAsCommand(import.meta.url, () => {
  writeMemberName(process.argv.slice(2), text => process.stdout.write(text));
}, {realpath: true});
