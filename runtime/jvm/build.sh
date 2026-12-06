#!/bin/sh
# Build the JVM runtime into a jar the backend embeds.
#
# `--release 8` is not incidental: it fixes the language level and the platform
# signatures javac compiles against, and it is what pins the class version at
# 52. It does *not* by itself keep `invokedynamic` out -- a lambda compiles to
# `LambdaMetafactory` at version 52 -- so `runtime_jar.rs` asserts the jar
# contains none rather than trusting that this flag did it.
#
# `--date` makes the archive reproducible: without it every rebuild differs in
# its timestamps and the drift test could never pass.
#
# **One JDK builds it: the one `jdk.txt` declares.** `--release 8` fixes the
# class version, not the bytes: javac 21 and 27 infer different stack-map frame
# types and line tables for the same source, and the manifest names the JDK's
# vendor. So the tools come from `$JAVA_HOME` only, never from PATH, and a
# JAVA_HOME whose `release` file lacks either declared line is refused by name
# rather than producing a different jar.
#
# `$1` is where the jar goes, defaulting to beside the sources. A test passes a
# temporary path so it can rebuild and compare without touching the checked-in
# artifact -- which is the whole point of a drift check.
set -eu
# Archive member ordering must not depend on the embedding shell's locale.
# Fixed timestamps alone still let en_US and C produce different jar bytes.
LC_ALL=C
export LC_ALL
root=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
nts_jvm_flags=$(cat "$root/test-vm-flags.txt")
nts_jdk_flags=$(sed 's/^/-J/' "$root/test-vm-flags.txt")
jar_date=$(cat "$root/jar-date.txt")
jar_path=${1:-$root/nts-runtime.jar}
declared=$(awk '!/^#/ && NF' "$root/jdk.txt")
declared_name=$(printf '%s\n' "$declared" | awk -F= '{gsub(/"/,"",$2); printf "%s%s", (NR>1?" ":""), $2}')
refuse() {
  echo "runtime/jvm/build.sh: the runtime jar is built by $declared_name (runtime/jvm/jdk.txt); $1" >&2
  exit 1
}
[ -n "${JAVA_HOME:-}" ] || refuse "JAVA_HOME is unset"
[ -f "$JAVA_HOME/release" ] || refuse "JAVA_HOME=$JAVA_HOME has no release file"
found_name=$(awk -F= '$1=="IMPLEMENTOR"||$1=="JAVA_RUNTIME_VERSION"{gsub(/"/,"",$2); v[$1]=$2} END{printf "%s %s", v["IMPLEMENTOR"], v["JAVA_RUNTIME_VERSION"]}' "$JAVA_HOME/release")
printf '%s\n' "$declared" | awk 'NR==FNR{have[$0]=1; next} !($0 in have){exit 1}' "$JAVA_HOME/release" - \
  || refuse "JAVA_HOME=$JAVA_HOME is $found_name"
javac=$JAVA_HOME/bin/javac
jar=$JAVA_HOME/bin/jar
# **The classes go to a directory of this run's own.** They went to
# `$root/classes`, removed first and last: two builds at once -- the drift test
# (runtime_jar.rs) and the sabotage test (jvm_sabotage.rs), which the gate now
# runs side by side -- removed each other's classes mid-compile, and one failed
# with `file not found: runtime/jvm/classes/sources.txt` (2026-10-07).
out=$(mktemp -d "${TMPDIR:-/tmp}/nts-jvm-classes.XXXXXX")
trap 'rm -rf "$out" "$out.list"' EXIT
find "$root/src" -name '*.java' | sort > "$out/sources.txt"
"$javac" $nts_jdk_flags --release 8 -encoding UTF-8 -Xlint:-options -d "$out" @"$out/sources.txt"
rm -f "$out/sources.txt"
# The Unicode License V3 text the normalization tables are printed under. A
# program's jar keeps it exactly when it keeps the tables
# (`compiler/codegen/jvm/src/program_runtime.rs`), so every package built from
# that jar carries it: the APK step keeps a jar's LICENSE files.
mkdir -p "$out/notices/unicode-data"
cp "$root/../../compiler/unicode/data/LICENSE" "$out/notices/unicode-data/LICENSE"
(
  cd "$out"
  find . -name '*.class' | sed 's|^\./||' | sort > "$out.list"
  echo notices/unicode-data/LICENSE >> "$out.list"
  "$jar" $nts_jdk_flags --create --file "$jar_path" \
      --date="$jar_date" \
      $(cat "$out.list")
  rm -f "$out.list"
)
rm -rf "$out"
echo "built $jar_path"
