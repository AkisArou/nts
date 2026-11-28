// Fixed catalogue roles for shell and Java-source consumers.
import assert from "node:assert/strict";
import {resolve} from "node:path";
import {pathToFileURL} from "node:url";
import names from "../../compiler/codegen/jvm/generated-members.json" with {type: "json"};

const fixed: Readonly<Record<string, string>> = names.fixed;

export function writeMemberName([role, ...extra]: readonly string[], write: (text: string) => void): void {
  const member = role && Object.hasOwn(fixed, role) ? fixed[role] : undefined;
  assert(extra.length === 0 && typeof member === "string",
    "usage: member-name.ts <fixed catalogue role>");
  write(member + "\n");
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href)
  writeMemberName(process.argv.slice(2), text => process.stdout.write(text));
