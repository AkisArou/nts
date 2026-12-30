// Used on a driver transition only. A matching native executable has already
// been counted on the candidate arm with the current instrument and work size.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";
import { fileURLToPath } from "node:url";
import { durableRecord } from "../gate/durable-record.ts";
import { COUNT_INSTRUMENT_EXIT, COUNT_REPLAY_REQUEST } from "./count-driver.ts";

export const RECOUNT_DRIVER = fileURLToPath(new URL("./recount-driver.ts", import.meta.url));
export const COUNT_DRIVER = fileURLToPath(new URL("./count-driver.ts", import.meta.url));
export const RECOUNT_RECEIPTS = "NTS_COUNT_RECOUNT_RECEIPTS";
export const RECOUNT_ARM = "NTS_COUNT_RECOUNT_ARM";

if (process.argv[1] === RECOUNT_DRIVER) {
  const argv = process.argv.slice(2);
  const [, , settling, separator, program, ...args] = argv;
  const directory = process.env[RECOUNT_RECEIPTS];
  if (!directory || !program || settling !== "aot" || separator !== "--" || args.length ||
    !/\.(nts|ntsllvm)$/.test(program)) {
    process.exitCode = COUNT_INSTRUMENT_EXIT;
    console.error("recount driver: expected a native AOT executable without arguments");
  } else {
    const file = join(directory, basename(program) + ".json");
    const digest = createHash("sha256").update(readFileSync(program)).digest("hex");
    const replay = process.env[COUNT_REPLAY_REQUEST];
    const capture = process.env[RECOUNT_ARM] === "candidate";
    const receipt = !capture && existsSync(file) ? JSON.parse(readFileSync(file, "utf8")) as {
      digest: string; replay?: string; stdout: string;
    } : undefined;
    if (receipt?.digest === digest && receipt.replay === replay) {
      writeFileSync(file + ".reused", "");
      process.stdout.write(receipt.stdout);
    } else {
      const { status, signal, stdout } = spawnSync(process.execPath, [COUNT_DRIVER, ...argv],
        { encoding: "utf8", stdio: ["inherit", capture ? "pipe" : "inherit", "inherit"] });
      if (signal) process.kill(process.pid, signal);
      else if (status !== 0) process.exitCode = status ?? COUNT_INSTRUMENT_EXIT;
      else if (capture) {
        durableRecord(file, { digest, replay, stdout });
        process.stdout.write(stdout);
      }
    }
  }
}
