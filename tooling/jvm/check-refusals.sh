#!/bin/sh
# Every refusal an interop project documents, produced on demand.
#
# `src/refused.ts` carries lines like
#
#     // TS2365: Operator '+' cannot be applied to types 'bigint' and '1'.
#     //
#     //   const wrong = catalog.id() + 1;
#
# and its header says each was measured by writing the line and running `nts
# check`. That is a claim about one afternoon, not a check -- and the file's own
# history is the argument for this script: an earlier version quoted **nine
# `NTS41xx` codes that do not exist in the compiler**, invented while writing
# prose, in the one file whose whole job is to be believed about refusals.
#
# So each pair is produced: the commented line is uncommented, `nts check` runs,
# and the code beside it must appear. A claim that has stopped being true fails
# here rather than misleading a reader -- which matters most for the ones that
# *should* stop being true, because the lane is meant to support more over time.
#
# **Every probe runs in a private mirror of the project, never in the tree.**
# This script used to uncomment each line in the tracked `src/refused.ts` itself
# and copy the original back afterwards. Restored or not, every concurrent
# reader of the tree -- another gate step, the selector, an agent -- saw edited
# source while a probe ran, and a kill mid-probe left it edited (#1185). The
# mirror is the project's own files at their repository-relative paths, so the
# relative `extends` and node's resolution of `@nts/config` find what they find
# in the tree, and the only file a probe writes is the mirror's copy.
#
# # `nts check` cannot observe an `NTS` code, and that is worth knowing here
#
# `check` stops after the frontend. Every `NTS` diagnostic is produced by
# lowering, below that, so a harness built on `check` can verify a claim about a
# `TS` code and **never** one about an `NTS` code -- and reports the second as
# "not produced" rather than as "not observable from here".
#
# This script ran `check` until 2026-09-15 and every claim in every `refused.ts`
# happened to be a `TS` code, so the hole sat under a passing harness until the
# first lowering claim arrived. It then took four wrong explanations to find,
# three of them committed or nearly so, because "the refusal did not fire" and
# "this command cannot see the refusal" are indistinguishable from the output.
#
# The general shape, for anyone writing another one of these: a tool that
# answers in the vocabulary of a *result* when the honest answer is about
# *itself*. `emit-c` exiting 0 while refusing is the same thing one lane over.
set -eu
here=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd -P)
project=$(CDPATH= cd -- "${1:?usage: check-refusals.sh <example-dir>}" && pwd -P)
nts=${NTS_BIN:-"$here/target/release/nts"}

[ -f "$project/src/refused.ts" ] || { echo "check-refusals: no $project/src/refused.ts"; exit 0; }
case $project in
  "$here"/*) relative=${project#"$here"/} ;;
  *) echo "check-refusals: $project is not inside $here"; exit 1 ;;
esac

# The run's own scratch: the mirror, the snapshot the claims are read from, and
# `emit-jvm`'s class files, which this never reads -- the diagnostics are on
# stdout, and the class files are a side effect of the only command that reports
# a lowering refusal.
out=$(mktemp -d "${TMPDIR:-/tmp}/nts-check-refusals.XXXXXX")
trap 'rm -rf "$out"' EXIT

# The project is copied, not linked: a probe writes its `src/refused.ts`, and a
# link would lead that write, or a canonicalised path, back into the tree. Its
# build output and any install are not the project. What it reads from outside
# its own directory -- the fixtures' base config its `tsconfig.json` extends,
# and the hoisted `@nts/config` install beside it (`tests/interop/package.json`
# says why there is one) -- is only read, so it is linked.
mirror="$out/tree"
mkdir -p "$mirror/$relative"
(cd "$project" && find . -mindepth 1 -maxdepth 1 ! -name target ! -name node_modules \
  -exec cp -R {} "$mirror/$relative/" \;)
parent=$(dirname -- "$relative")
for input in tsconfig.fixtures.json "$parent/package.json" "$parent/node_modules"; do
  ln -s "$here/$input" "$mirror/$input"
done

# **One snapshot, read once.** The claims and every probe's source come from
# this copy, so an edit to the tree's file during the run cannot pair one
# version's claims with another's lines -- and an uncommitted `refused.ts` is
# checked as it stands, which is what someone editing it wants.
probe="$mirror/$relative/src/refused.ts"
file="$out/refused.snapshot.ts"
cp -f "$probe" "$file"

# Each claim is a `// TSxxxx:` line and the nearest `//   <code>` under it.
#
# **The message is carried too, and asserted.** Until 2026-09-15 only the code
# was: a claim reading `TS2339: ... on type 'HashMap<string, Integer>'` passed
# while the compiler said `HashMap<string, number>`, because both are TS2339.
# That is the same failure this file exists to prevent, one level up -- the
# prose was authoritative-looking and nothing read it. A code identifies a
# *kind* of refusal; the message is the claim about this one.
claims=$(awk '
  /^[[:space:]]*\/\/ (TS|NTS)[0-9]+:/ {
    code = $2; sub(/:$/, "", code)
    text = $0; sub(/^[[:space:]]*\/\/ (TS|NTS)[0-9]+: /, "", text)
    next
  }
  code != "" && /^[[:space:]]*\/\/   [^ ]/ {
    line = $0; sub(/^[[:space:]]*\/\/   /, "", line)
    print code "\t" text "\t" line; code = ""
  }
' "$file")

[ -n "$claims" ] || { echo "check-refusals: $project documents no refusals"; exit 0; }

checked=0
printf '%s\n' "$claims" | while IFS="$(printf '\t')" read -r code text line; do
  [ -n "$code" ] || continue
  # The snapshot with exactly this line uncommented, in the mirror, then ask.
  awk -v want="$line" '
    { indented = $0; sub(/^[[:space:]]*\/\/   /, "  ", indented) }
    index($0, "//   " want) { print indented "  void 0;"; next }
    { print }
  ' "$file" > "$probe"
  # **`emit-jvm`, not `check`, and this cost a wrong conclusion to find.**
  #
  # `check` stops after the frontend and reports what the *checker* refuses. A
  # lowering refusal -- every `NTS` code -- is produced further down, so a claim
  # about one could never be verified here: the probe ran, the refusal fired
  # somewhere `check` does not look, and the arm read as "not produced".
  #
  # Diagnosed three times before being measured, and one of the wrong answers
  # was written down and committed: that `refused` is exported and uncalled, so
  # lowering never reaches it. Calling it changed nothing. Nor did constructing
  # the receiver locally, nor the statement's shape. Running `emit-jvm` on the
  # same file fires the refusal first try, and the difference between the two
  # commands was the whole of it.
  #
  # `emit-jvm` reports the checker's errors too -- a `TS2365` arm produces
  # identically under both -- so this is strictly wider and nothing is lost.
  answer=$("$nts" emit-jvm "$mirror/$relative/tsconfig.json" --out "$out/classes" 2>&1 || true)
  case $answer in
    *"$code"*) ;;
    *)
      printf '  %-8s NOT PRODUCED by: %s\n' "$code" "$line"
      printf '%s\n' "$answer" | sed 's/^/      /' | head -6
      exit 1 ;;
  esac
  # The code matched. Now the words, which are the actual claim. A message that
  # spans more than the first comment line is checked as far as that line goes.
  case $answer in
    *"$text"*) printf '  %-8s %s\n' "$code" "$line" ;;
    *)
      printf '  %-8s SAYS SOMETHING ELSE: %s\n' "$code" "$line"
      printf '    claimed: %s\n' "$text"
      printf '%s\n' "$answer" | grep -F "$code" | sed 's/^/    actual:  /' | head -3
      exit 1 ;;
  esac
  checked=$((checked + 1))
done

echo "check-refusals: $(printf '%s\n' "$claims" | wc -l | tr -d ' ') claim(s) produced"
