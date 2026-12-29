// The evidence of a published benchmark run: the whole sealed run, with its
// build commands, raw samples, attempts and logs, as one compressed file in
// the folder of kept evidence (AGENTS.md). The committed record names the file
// and its SHA-256 and holds everything a verdict or a page needs, so no reader
// of the records opens it. A caller names the folder, so a test's is its own.
import { createHash } from "node:crypto";
import { closeSync, existsSync, fsyncSync, mkdirSync, openSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { constants, zstdCompressSync, zstdDecompressSync } from "node:zlib";
import { durableBytes } from "../gate/durable-record.ts";
import { hostObservations } from "../gate/host-observations.ts";

/** Where a record says its evidence is, and the SHA-256 of that compressed file. */
export type Evidence = { path: string; sha256: string };

/** The folder of kept evidence, relative to ~/.cache, as its index names it. */
const KEEP = "nts-scratch/keep";
const RUNS = "nts-benchmarks";
/** This machine's folder of kept evidence, which no cleanup empties. */
export const keepFolder = (): string => join(homedir(), ".cache", KEEP);
const nameOf = (id: string): string => `${RUNS}/${id}.json.zst`;
/** A run's evidence path, as its record names it on every machine. */
export const evidencePath = (id: string): string => `~/.cache/${KEEP}/${nameOf(id)}`;
/** Free space the folder keeps past the file being written, for its index and other work's evidence. */
const RESERVE_BYTES = 2 ** 30;

const sha256 = (bytes: Buffer): string => createHash("sha256").update(bytes).digest("hex");
const compress = (body: string): Buffer => zstdCompressSync(body, { params: {
  [constants.ZSTD_c_compressionLevel]: 19,
  [constants.ZSTD_c_enableLongDistanceMatching]: 1,
  [constants.ZSTD_c_checksumFlag]: 1,
} });

/** Appends `line` to one of the folder's lists and syncs it, unless the list has it. */
function list(path: string, line: string): void {
  const text = existsSync(path) ? readFileSync(path, "utf8") : "";
  if (text.split("\n").includes(line)) return;
  const file = openSync(path, "a");
  try {
    writeFileSync(file, (text && !text.endsWith("\n") ? "\n" : "") + line + "\n");
    fsyncSync(file);
  } finally { closeSync(file); }
}

/**
 * A run's evidence, ready to store: what its record will name, and `store`,
 * which writes the file, then its rows in the folder's index.tsv and
 * SHA256SUMS, each synced. Evidence already kept for the run is used as it is
 * when it holds the same run, and refused when it holds another.
 */
export function prepareEvidence(keep: string, id: string, body: string,
  freeBytes: (folder: string) => number = (folder) => hostObservations().disk(folder).freeBytes):
  { evidence: Evidence; store: () => void } {
  const name = nameOf(id), path = join(keep, name), kept = existsSync(path) ? readFileSync(path) : null;
  const same = kept !== null && zstdDecompressSync(kept).toString("utf8") === body;
  const bytes = same ? kept : compress(body), digest = sha256(bytes);
  const store = () => {
    if (kept && !same) throw new Error(`the evidence kept for benchmark run ${id} holds a different run: ${path}`);
    if (!kept) {
      mkdirSync(join(keep, RUNS), { recursive: true });
      const free = freeBytes(keep), needed = bytes.length + RESERVE_BYTES;
      if (free < needed)
        throw new Error(`no room for the evidence of benchmark run ${id}: ${keep} has ${free} bytes free and needs ${needed}`);
      try { durableBytes(path, bytes); }
      catch (error) { throw new Error(`the evidence of benchmark run ${id} was not kept in ${keep}: ${error instanceof Error ? error.message : String(error)}`, { cause: error }); }
    }
    list(join(keep, "SHA256SUMS"), `${digest}  ${name}`);
    list(join(keep, "index.tsv"), [`${KEEP}/${name}`, `${KEEP}/${name}`, digest, `results/benchmarks/runs/${id}.json`].join("\t"));
  };
  return { evidence: { path: evidencePath(id), sha256: digest }, store };
}

/** The sealed run a record's evidence holds; null when this machine does not have the file. */
export function readEvidence(keep: string, id: string, evidence: Evidence): unknown {
  const path = join(keep, nameOf(id));
  if (!existsSync(path)) return null;
  const bytes = readFileSync(path), found = sha256(bytes);
  if (found !== evidence.sha256) throw new Error(`${path} has SHA-256 ${found}, not the record's ${evidence.sha256}`);
  return JSON.parse(zstdDecompressSync(bytes).toString("utf8"));
}
