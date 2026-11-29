#!/bin/sh
# nts-gate-capabilities: jvm
# Build the Java library, generate the declarations from it, and check them
# against what is committed.
#
# `types/com.example.d.ts` is GENERATED as of this script existing. It used to
# be hand-written as the specification for the generator; keeping both would be
# two answers to one question, and the generator has already corrected the
# hand-written version once.
#
# Skips loudly without a JDK: a skip that prints nothing is indistinguishable
# from a pass.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
nts_jvm_flags=$(cat "$root/runtime/jvm/test-vm-flags.txt")
nts_jdk_flags=$(sed 's/^/-J/' "$root/runtime/jvm/test-vm-flags.txt")
nts=${NTS_BIN:-"$root/target/release/nts"}


if ! command -v javac > /dev/null 2>&1; then
  echo "SKIP java-from-ts: no javac on PATH"
  exit 0
fi

out=${1:-"$here/target"}
[ -n "${1:-}" ] || rm -rf "$out"
mkdir -p "$out"

# **One command for both halves.** This was a `javac` over `java/com/example`
# and, sixty lines below, an `emit-jvm` over the TypeScript -- two builds of one
# artifact, in a script that had to know the classpath relating them. The config
# declares `native: [sources({ dir: "java" })]`, so the build compiles the Java,
# emits the TypeScript and packages them together.
#
# `$out/catalog.jar` went with it: it was created here and read by nothing, and
# the jar the build produces supersedes it.
#
# Everything below is an assertion rather than a build step, which is why this
# file is not a one-line call: the declaration drift check, the consumer, its
# exact output, and the refusal check are what the example is *for*.
NTS_CHECKERS=1 "$nts" build "$here/tsconfig.json" \
  --out "$out/build" > "$out/build.log" 2>&1 || { cat "$out/build.log"; exit 1; }
built="$out/build/api/java-8"

# One declaration file contains both TypeScript types and JVM contracts.
generated="$out/com.example.d.ts"
"$nts" bind --classes "$built" --package com.example --out "$out" \
  --overrides "$here/bind.overrides.json"

if [ "${NTS_REGENERATE:-}" = "1" ]; then
  cp "$generated" "$here/types/com.example.d.ts"
  echo "regenerated types/com.example.d.ts"
elif ! diff -u "$here/types/com.example.d.ts" "$generated"; then
  echo "the generated declarations changed. If that was intended:"
  echo "  NTS_REGENERATE=1 $0"
  exit 1
fi

# **And run it**, which is the half that was missing. Until this existed the
# script checked the *binder* -- that the generated declarations match what is
# committed -- and never compiled the TypeScript beside them. `new
# Catalog("widgets")`, the first line of `src/main.ts`, was refused for an
# unknown length of time under a comment reading "This file compiles, and
# lowers", and nothing here would ever have said so.
emitted="$built"
# The build above already emitted; this reads its log. A `TS2339` used to
# surface as a bare non-zero exit and an empty log, which is why the log is
# captured and grepped rather than left on the terminal.
# **The log it greps and the log it prints have to be the same file.** These
# read `build.log` and printed `emit.log`, which this flow never writes -- so a
# real refusal came out as three lines of `sed: can't read .../emit.log` and the
# message naming the construct was never shown. The gate step went red for a day
# with the cause on disk and unprinted: `NTS4001 a bound member wanting \`[I\`
# from a growable array`, which is one line and says exactly what to do.
if grep -qE "^([^[:space:]]+ )?TS[0-9]{4}|does not typecheck" "$out/build.log"; then
  echo "java-from-ts: the program does not typecheck:"
  grep -E "^([^[:space:]]+ )?TS[0-9]{4}|does not typecheck" "$out/build.log" | sed 's/^/    /'
  exit 1
fi
if grep -qE "NTS[0-9]{4}" "$out/build.log"; then
  echo "java-from-ts: the program did not lower:"
  grep -E "NTS[0-9]{4}" "$out/build.log" | sed 's/^/    /'
  exit 1
fi

cat > "$out/Driver.java" <<'DRIVER'
public final class Driver {
    public static void main(String[] a) { System.out.println(nts.gen.Program.main()); }
}
DRIVER
javac $nts_jdk_flags -cp "$emitted:$emitted/nts-runtime.jar" -d "$out" "$out/Driver.java"
answer=$(java $nts_jvm_flags -Xverify:all -cp "$out:$emitted:$emitted/nts-runtime.jar" Driver)
echo "java-from-ts: $answer"


# **The whole line, now that none of it is knowingly wrong.** This used to
# check two values and say why: `Catalog.MAX` read `0` where Java says `512`,
# because a declared numeric constant folded to zero in shared lowering, and
# asserting the output whole would have written that wrong value down as
# expected. That is fixed, so the check is the answer rather than a sample of
# it.
#
# Each field is a matrix row and several would survive a plausible break: `515`
# is `hits + MAX` computed in Java, `9007199254740993` is 2^53+1 surviving as a
# bigint, `65535` is nowhere here but `s:x` is a bound `String` round trip, and
# `k` and the trailing `widgets` are a static nested class and an inner one.
expected="catalog 3 512 10 0 0 widgets 515 4 9007199254740993 1 3 0 3 s:x 6 6 widgets 3 2 k widgets 4 5"  # the trailing 4 is `weigh`, a TypeScript Map crossing in with no copy
if [ "$answer" != "$expected" ]; then
  echo "java-from-ts: the answer changed."
  echo "  expected: $expected"
  echo "  actual:   $answer"
  exit 1
fi

# **After the answer check, not before it.** This used to run above, and under
# `set -e` its exit killed the script before the line was ever compared -- so
# during any edit that left `refused.ts` dirty, which is the normal state while
# working on it, the assertion this whole file is built around silently did not
# run. It looked like a failing build either way, which is why it survived: the
# exit code was 1 for a different reason than the one being read. The check no
# longer refuses a dirty `refused.ts` (it probes a private copy), but a claim
# that stops being true still exits, so it stays after the answer.
# And every refusal this project documents, produced rather than asserted in
# prose. `src/refused.ts` used to quote nine `NTS41xx` codes that do not exist
# in the compiler; the first run of this script found a tenth kind of wrong --
# a claim whose line could not reach the refusal it named, because the type was
# never imported.
sh "$root/tooling/jvm/check-refusals.sh" "$here"

