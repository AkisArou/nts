import assert from "node:assert/strict";
import { test } from "node:test";
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { chmodSync, lstatSync, mkdirSync, readFileSync, readlinkSync, symlinkSync, unlinkSync, writeFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { cargoSync } from "../gate/cargo.ts";
import { gitArguments } from "../gate/git-arguments/main.ts";
import { fixtureEnvironment } from "../gate/test-environment.ts";
import { testScratch } from "../gate/test-scratch.ts";
import { digestOf, requireCoveredDepInfo, sourceDigest, sourcePathDifferences, sourceRoots, uncoveredDepInfo, type SourceBinary } from "./source-identity.ts";
import { acceptedRevision, acceptedRevisionData } from "../gate/accepted-revision-data.ts";
import { scratchRepo } from "../landing/scratch-repo.ts";

const root = fileURLToPath(new URL("../..", import.meta.url));
const BINARIES: { binary: SourceBinary; crate: string }[] = [{ binary: "nts", crate: "nts-cli" }, { binary: "nts-bench", crate: "nts-bench" }];

test("each binary's roots cover its whole Cargo path-dependency closure", t => {
  const metadata = cargoSync(["metadata", "--format-version", "1", "--offline", "--locked"], { cwd: root, env: fixtureEnvironment(t), encoding: "utf8", maxBuffer: 1 << 28 });
  assert.equal(metadata.status, 0, metadata.stderr);
  const parsed = JSON.parse(metadata.stdout) as {
    workspace_root: string;
    packages: { id: string; name: string; source: string | null; manifest_path: string;
      targets:{kind:string[];src_path:string}[] }[];
    resolve: { nodes: { id: string; deps: { pkg: string; dep_kinds: { kind: string | null }[] }[] }[] };
  };
  const packages = new Map(parsed.packages.map((one) => [one.id, one]));
  const nodes = new Map(parsed.resolve.nodes.map((node) => [node.id, node]));
  for (const { binary, crate } of BINARIES) {
    const roots = sourceRoots(binary);
    const start = parsed.packages.find((one) => one.name === crate)!.id, seen = new Set<string>(), pending = [start];
    while (pending.length) {
      const id = pending.pop()!;
      if (seen.has(id)) continue;
      seen.add(id);
      // What links into the binary or builds it: normal and build edges, never dev-only ones.
      for (const dep of nodes.get(id)!.deps) if (dep.dep_kinds.some((kind) => kind.kind === null || kind.kind === "build")) pending.push(dep.pkg);
    }
    const packagesInTree = [...seen].map((id) => packages.get(id)!).filter((one) => one.source === null);
    assert.ok(packagesInTree.length > 10, `${crate} has a path closure`);
    const sources=packagesInTree.flatMap(one=>[one.manifest_path,...one.targets
      .filter(target=>target.kind.some(kind=>['lib','bin','custom-build','proc-macro'].includes(kind)))
      .map(target=>target.src_path)]).map(path=>relative(parsed.workspace_root,path));
    const uncovered = sources.filter((source) => !roots.some((path) => source === path || source.startsWith(path + "/")));
    assert.deepEqual(uncovered, [], `${binary}'s roots in tooling/cli/source-roots.txt miss path dependencies of ${crate}`);
    for (const file of ["Cargo.toml", "Cargo.lock"]) assert.ok(roots.includes(file), `${binary} covers ${file}`);
  }
});

test("control: a closure check over a list missing one dependency names it", () => {
  const roots = sourceRoots("nts", "nts: Cargo.toml Cargo.lock compiler\n");
  assert.deepEqual(roots, ["Cargo.toml", "Cargo.lock", "compiler"]);
  const missing = ["compiler/core", "tooling/deps"].filter((directory) => !roots.some((path) => directory === path || directory.startsWith(path + "/")));
  assert.deepEqual(missing, ["tooling/deps"]);
  assert.throws(() => sourceRoots("nts-bench", "nts: compiler\n"), /names no roots for nts-bench/);
});

for (const { binary } of BINARIES) test(`${binary}: source identity uses file paths and bytes in a private checkout`, t => {
  const repository = testScratch(t, "source-identity");
  const env = fixtureEnvironment(t);
  const git = (args: string[]) => execFileSync("git", gitArguments(args), { cwd: repository, env, encoding: "utf8" }).trim();
  mkdirSync(join(repository, "compiler"));
  mkdirSync(join(repository, "tooling/cli"),{recursive:true});
  const recipe=join(repository,"tooling/cli/source-roots.txt");
  writeFileSync(recipe,`${binary}: compiler\npinned: third_party/node-source\n`);
  const source = join(repository, "compiler/source.rs"), original = "fn source() {}\n";
  const sibling = join(repository, "compiler/sibling.rs"), siblingBytes = "fn sibling() {}\n";
  writeFileSync(source, original); chmodSync(source, 0o644);
  writeFileSync(sibling, siblingBytes);
  git(["init", "--quiet", "--initial-branch=main"]);
  git(["config", "core.fileMode", "true"]);
  git(["add", "."]);
  git(["commit", "--quiet", "-m", "source identity fixture"]);
  const head = git(["rev-parse", "HEAD"]);
  const onDisk = () => {
    // The working-tree side, as source_identity.rs reads it: tracked or untracked-not-ignored files that exist.
    const listed = git(["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", ...sourceRoots(binary,readFileSync(recipe,"utf8"))])
      .split("\0").filter(Boolean);
    const files = [...new Set(listed)].filter((path) => lstatSync(join(repository, path), { throwIfNoEntry: false }))
      .map((path) => ({ path, content: lstatSync(join(repository, path)).isSymbolicLink() ? Buffer.from(readlinkSync(join(repository, path))) : readFileSync(join(repository, path)) }));
    return digestOf(files);
  };
  const atHead = sourceDigest(repository, head, binary);
  const differences = () => sourcePathDifferences(repository, head, binary, env);
  assert.equal(onDisk(), atHead, "a clean checkout is its commit");
  assert.deepEqual(differences(), { checkoutOnly: [], commitOnly: [] });

  writeFileSync(source, original + " ");
  assert.notEqual(onDisk(), atHead, "one edited byte changes the digest");
  writeFileSync(source, original);
  assert.equal(onDisk(), atHead, "restoring the edit restores the clean digest");

  const untracked = join(repository, "compiler/untracked.rs");
  writeFileSync(untracked, original);
  assert.notEqual(onDisk(), atHead, "an untracked file changes the digest even with identical bytes");
  assert.deepEqual(differences(), { checkoutOnly: ["compiler/untracked.rs"], commitOnly: [] });
  unlinkSync(untracked);
  assert.equal(onDisk(), atHead, "removing the untracked file restores the clean digest");

  unlinkSync(sibling);
  assert.notEqual(onDisk(), atHead, "a deleted tracked file changes the digest");
  assert.deepEqual(differences(), { checkoutOnly: [], commitOnly: ["compiler/sibling.rs"] });
  writeFileSync(sibling, siblingBytes);
  assert.equal(onDisk(), atHead, "restoring the deleted file restores the clean digest");

  chmodSync(source, 0o755);
  assert.match(git(["diff", "--summary"]), /mode change 100644 => 100755/);
  assert.equal(onDisk(), atHead, "mode-only changes are excluded from the path/content identity");
  chmodSync(source, 0o644);

  writeFileSync(source, original + " ");
  git(["add", "."]);
  git(["commit", "--quiet", "-m", "edited source"]);
  const next = git(["rev-parse", "HEAD"]);
  assert.notEqual(next, head);
  assert.notEqual(sourceDigest(repository, next, binary), atHead, "a commit with edited sources has a different digest");
  assert.equal(sourceDigest(repository, head, binary), atHead, "the original revision retains its digest");
  assert.equal(onDisk(), sourceDigest(repository, next, binary), "the edited checkout agrees with its new commit");

  writeFileSync(recipe,`${binary}: compiler/source.rs\npinned: third_party/node-source\n`);
  git(["add",recipe]);
  git(["commit","--quiet","-m","narrow the identity recipe"]);
  assert.equal(sourceDigest(repository,head,binary),atHead,"old pins keep the recipe in their own commit");
  assert.notEqual(sourceDigest(repository,git(["rev-parse","HEAD"]),binary),sourceDigest(repository,next,binary));
});

test("source digests use the Rust build script's format and byte order of path", () => {
  assert.equal(digestOf([{ path: "b", content: Buffer.from("2") }, { path: "a", content: Buffer.from("1") }]),
    createHash("sha256").update(`nts-source-v1\na\0${createHash("sha256").update("1").digest("hex")}\nb\0${createHash("sha256").update("2").digest("hex")}\n`).digest("hex"),
    "the format source_identity.rs states, in byte order of path");
});

test("every repository file a binary's dep-info names lies under its roots or a pinned path", () => {
  const roots = readFileSync(join(root, "tooling/cli/source-roots.txt"), "utf8");
  const info = (paths: string[]) => `${root}target/release/nts: ${paths.map((path) => root + path).join(" ")}\n`;
  const read = ["Cargo.lock", "build/../.tool-versions", "build/../tooling/config/src/profiles/data.json", "build/../third_party/node-source/LICENSE",
    "tooling/differential/src/../../../results/differential-call-costs/calibration.json", "compiler/frontend-tsrs/../../rust-toolchain.toml", "target/release/build/x/out/gen.rs"];
  assert.deepEqual(uncoveredDepInfo(info(read), "nts", roots), [], "normalized, pinned and build output paths are covered or ignored");
  // Control: the roots without the profiles directory miss the profile data nts build reads.
  const without = roots.replace(" tooling/config/src/profiles", "");
  assert.notEqual(without, roots);
  assert.deepEqual(uncoveredDepInfo(info(read), "nts", without), ["tooling/config/src/profiles/data.json"]);
  assert.deepEqual(uncoveredDepInfo(info(["Cargo.lock", "tooling/bootstrap/awfy.pin"]), "nts-bench", roots.replace(" tooling/bootstrap/awfy.pin", "")), ["tooling/bootstrap/awfy.pin"]);
  assert.throws(() => uncoveredDepInfo("target/release/nts: /x/y.rs\n", "nts", roots), /names no Cargo.lock/);
});

test("binary dep-info owns the linked include's target at the nominated revision", t => {
  const {root,git,commit}=scratchRepo(t,"linked-source-identity");
  const alias="tooling/bench/src/bench-input.txt",target="tooling/bench/build-records.ts";
  const recipe="tooling/cli/source-roots.txt",roots="nts-bench: Cargo.lock tooling/bench/src",pins="\npinned: third_party/node-source\n";
  commit({"Cargo.lock":"","tooling/bench/src/control.txt":"covered", [target]:"export {};",[recipe]:roots+pins},"binary inputs");
  symlinkSync("../build-records.ts",join(root,alias));
  git(["add",alias]);
  const linked=commit({},"compile through the link");
  const binary=join(root,"nts-bench");
  const info=(path:string)=>writeFileSync(binary+".d",binary+": "+join(root,"Cargo.lock")+" "+join(root,path)+"\n");
  const verify=(revision=linked)=>requireCoveredDepInfo(binary,"nts-bench",root,revision);
  info("tooling/bench/src/control.txt");
  assert.doesNotThrow(()=>verify());
  info(alias);
  assert.throws(()=>verify(),/reads files outside its source roots.*tooling\/bench\/build-records\.ts/);
  const covered=commit({[recipe]:roots+" "+target+pins},"cover the bytes behind the include");
  assert.doesNotThrow(()=>verify(covered));
  unlinkSync(join(root,alias));
  symlinkSync("control.txt",join(root,alias));
  assert.throws(()=>verify(),/bench-input\.txt.*link resolution differs from the nominated revision/);
});

test("the tracked CocoaPods Chirp.h link and its endpoint are covered together",t=>{
  const main=acceptedRevision(root);
  assert.ok(!("error" in main),JSON.stringify(main));
  const link=main.show(acceptedRevisionData(new URL("../../tests/interop/macos-pods/Pods/Headers/Public/Chirp/Chirp.h",import.meta.url)));
  const header=main.show(acceptedRevisionData(new URL("../../tests/interop/macos-pods/Chirp/Classes/Chirp.h",import.meta.url)));
  assert.equal(link,"../../../../Chirp/Classes/Chirp.h");
  assert.equal(typeof header,"string");
  const repo=scratchRepo(t,"chirp-source-identity");
  const pods="tests/interop/macos-pods",alias=pods+"/Pods/Headers/Public/Chirp/Chirp.h",target=pods+"/Chirp/Classes/Chirp.h";
  const recipe="tooling/cli/source-roots.txt";
  repo.commit({"Cargo.lock":"",[target]:header as string,[recipe]:"nts: Cargo.lock "+pods+"\npinned: third_party/node-source\n"},"covered Chirp header");
  mkdirSync(dirname(join(repo.root,alias)),{recursive:true});
  symlinkSync(link,join(repo.root,alias));
  repo.git(["add",alias]);
  const revision=repo.commit({},"tracked Chirp alias");
  const binary=join(repo.root,"nts");
  writeFileSync(binary+".d",binary+": "+join(repo.root,"Cargo.lock")+" "+join(repo.root,alias)+"\n");
  assert.doesNotThrow(()=>requireCoveredDepInfo(binary,"nts",repo.root,revision));
});
