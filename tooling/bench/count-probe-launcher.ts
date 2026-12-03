// Only historical nts-bench binaries need a Node launcher. They pass one
// hard-coded absolute driver entry to Node. Keep their root, working
// directory, other Node commands and module resolution at the candidate.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { basename, delimiter, join } from "node:path";
import { gitArguments } from "../gate/git-arguments/main.ts";
import { ToolingInstrumentError } from "../gate/step-result.ts";
import { hostTool } from "../gate/toolchain.ts";

export const COUNT_DRIVER_ENTRY = "tooling/bench/count-driver.ts";
const RECEIPT = "NTS_COUNT_PROBE_REDIRECT_RECEIPT";
const shellQuote = (value: string) => "'" + value.replaceAll("'", "'\\''") + "'";
const git = (root: string, ...args: string[]) => execFileSync("git", gitArguments(args), {
  cwd: root, encoding: "utf8", maxBuffer: 1 << 26,
});

export function requireCountCheckout(root: string, commit: string): void {
  const head = git(root, "rev-parse", "HEAD").trim();
  const dirty = git(root, "status", "--porcelain");
  if (head !== commit || dirty) throw new ToolingInstrumentError("tooling-setup",
    `native counts held: expected a clean checkout of ${commit} at ${root}, found ${head}${dirty ? ` with changes:\n${dirty.trimEnd()}` : ""}`);
}

export function countProbeLauncher(root: string, candidateBlob: string, driver: string, env: NodeJS.ProcessEnv,
  temporary = join("/run/user", String(process.getuid?.()))) {
  const node = hostTool("node", env);
  const path = env.PATH;
  if (!path) throw new ToolingInstrumentError("tooling-setup", "historical count launcher needs the original Node PATH");
  const driverEntry = join(realpathSync(root), COUNT_DRIVER_ENTRY);
  const directory = mkdtempSync(join(temporary, "nts-count-probe-"));
  const source = `#!/bin/sh
set -eu
export PATH=${shellQuote(path)}
receipt=\${${RECEIPT}-}
unset ${RECEIPT}
if [ "\${1-}" = ${shellQuote(driverEntry)} ]; then
  actual=$(git --no-optional-locks -C ${shellQuote(root)} hash-object --no-filters -- "$1")
  if [ "$actual" != ${shellQuote(candidateBlob)} ]; then
    printf '%s\\n' "historical count driver $1 has blob $actual, expected ${candidateBlob}" >&2
    exit 3
  fi
  case "$receipt" in
    ${shellQuote(directory)}/row-??????/redirects) ;;
    *) printf '%s\\n' "historical count driver $1 has no owned redirect receipt" >&2; exit 3 ;;
  esac
  if [ "$#" -lt 5 ] || [ "$4" != -- ]; then
    printf '%s\\n' "historical count driver $1 has unexpected arguments" >&2
    exit 3
  fi
  printf '%s\\n' "$5" >> "$receipt"
  shift
  set -- ${shellQuote(driver)} "$@"
fi
exec ${shellQuote(node)} "$@"
`;
  const close = () => rmSync(directory, { recursive: true, force: true });
  try { writeFileSync(join(directory, "node"), source, { flag: "wx", mode: 0o500 }); }
  catch (error) { close(); throw error; }
  const receipts = new Set<string>();
  const entries = (receipt: string) => existsSync(receipt) ? readFileSync(receipt, "utf8").trimEnd().split("\n") : [];
  return {
    sha256: createHash("sha256").update(source).digest("hex"),
    redirects: () => [...receipts].reduce((total, receipt) => total + entries(receipt).length, 0),
    row() {
      const receipt = join(mkdtempSync(join(directory, "row-")), "redirects");
      receipts.add(receipt);
      return {
        env: { PATH: directory + delimiter + path, [RECEIPT]: receipt },
        redirected: () => entries(receipt).map(binary => basename(binary)),
      };
    },
    close,
  };
}
