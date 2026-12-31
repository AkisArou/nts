#!/usr/bin/env bash
# How much reference counting each shape costs, and how much of it is necessary.
#
# The benchmark suite measures *time*, which mixes counting with allocation and
# with the cache. This measures the counting alone, which is the thing an
# elision pass is trying to remove -- and it needs no quiet machine and no
# calibration, so it can run in seconds rather than in half an hour.
#
# Two measurements, each against a floor that is an argument rather than a
# number, and the arguments are the point:
#
#   naive   what a correctness-first implementation emits, from `NTS_RC_NAIVE=1`
#   actual  the reference-counting operations this compiler emits today
#   ideal   what a person can *justify* as necessary, written down in `expected`
#           beside the argument for it
#   alloc   heap allocations of every kind in the measured run
#   floor   the same, for allocation: `allocated` in `expected`
#
# Counting was the first question and is nearly answered. Allocation is the
# second and is untouched by any of it: `awfy-bounce` spends five counting
# operations in the whole program and makes a hundred objects an iteration, so
# no elision could ever have reached it. A suite whose cases are all at their
# floor on one column has stopped being a ratchet, which is why there are two.
#
# `actual / naive` is the ratio Lobster reports when it says it eliminates 95%
# of reference operations. `actual - ideal` is the work queue. Without the third
# number this is a measurement; with it, it is a claim that can be wrong.
#
# Both columns are now at their floor on every case, which is what the sentence
# above warned about, twice over. So the work queue is empty and neither column
# ratchets *upward* any more -- and being above a floor used to be a note, which
# meant neither ratcheted downward either: a case could double its allocations
# and this exited green with a number nobody read. Above a floor is now a
# failure. That gives the suite back the half of a ratchet it can still do,
# which is refusing a regression; the other half -- marking progress -- needs a
# question these two columns no longer ask, and there is not one here yet.
#
# What it costs: a case whose floor is an argument the compiler has not yet
# reached cannot be committed. That is the ratchet working rather than a defect
# in it -- `string-append` and `readonly-anchor` were both written above their
# floor and closed in the same sitting -- but it is a real constraint on the
# order the work has to happen in, so it is written down rather than discovered.
#
# And every count is paired with a leak check, because zero operations is
# trivially reachable and catastrophically wrong. A case that counts less and
# leaks fails. That check earned itself on its second day: `store-elsewhere`
# leaked one object per call, at every chain length above two, in a collector
# that had been green on every other suite -- and no count disagreed, because
# the counts balanced perfectly while one object was never freed.
#
# What is counted is *operations emitted*, not objects touched: a retain or a
# release of null is a call and a branch that ran, and proving a reference
# non-null is the compiler's job too. So these numbers are larger than the
# object graph, and they should be.
#
# **Both native backends, against one argument.** Every case is measured on C
# and on LLVM, each against the same `expected`: an `ideal` is a claim about
# what the program needs, not about a backend. An LLVM row is a counting build
# (`nts emit-llvm --count-operations`) linked with the same counting runtime
# and harness, and the harness refuses a program that was not emitted for
# counting. Until it did, LLVM's typed releases counted nothing, its column
# read twenty rows below their ideal with the same allocations and answers as
# C, and nothing ran it (#1039, #1050). Where the two backends count
# differently a line below the rows says so, since that names the instrument
# or a backend, not the argument.
set -eu
cd "$(cd "$(dirname "$0")/../.." && pwd)"

NTS_CHECKERS=1
export NTS_CHECKERS
out=target/memory
mkdir -p "$out"

# **One case per process, several at once.** Each case writes only under its own
# `target/memory/<case>.*` and the two measurements in a case are compiled from
# scratch at -O2 -- seventy cases, 140 full runtime compiles -- so the loop was
# the whole of this step's four to five minutes and the cases share nothing.
# `--case <dir> <backend>` measures one on `c` or `llvm` and prints its row;
# the rows are printed in case order afterwards, so the table reads as it did.
# With `NTS_MEMORY_COUNTS` set it also writes the measured operations there,
# for the comparison across backends.
if [ "${1-}" = --case ]; then
  dir=$2
  backend=${3:?run.sh --case <dir> <c|llvm>}
  case "$backend" in
    c) emit=(emit-c) program=program.c ;;
    llvm) emit=(emit-llvm --count-operations) program=program.ll ;;
    *) echo "run.sh: unknown backend $backend" >&2; exit 2 ;;
  esac
  fail=0
  one_case() {
    name=$(basename "$dir")

    measure() { # $1 = subdir, rest = arguments to `env`
      local where="$out/$name.$backend.$1"
      rm -rf "$where" && mkdir -p "$where"
      # `-u` and not `NTS_RC_NAIVE=`: an empty assignment still *sets* the
      # variable, and the compiler asks whether it is set. Setting it empty made
      # both halves of this measurement naive and the ratio a flat 1.00, which
      # reads exactly like an elision pass that does nothing.
      # The harness owns a closed executable: it enters work and module init,
      # then drains the runtime. --entry alone would still name an open library
      # surface; --main selects product_roots' closed executable contract.
      if ! env "${@:2}" "${NTS_BIN:-./target/release/nts}" "${emit[@]}" "$dir/tsconfig.json" --out "$where" --main --entry work --rc \
           >/dev/null 2>&1; then
        echo "  $name: emit failed" >&2
        return 1
      fi
      if ! grep -qE '^double work\(double [^)]*\);$' "$where/program.h"; then
        echo "  $name: no exported work(number): number entry" >&2
        return 1
      fi
      # Every program/runtime source the emitter wrote, not a fixed pair: a case that converts case
      # gets `nts_unicode.c` beside the runtime, and one that does not still gets
      # exactly the two. Naming them here meant the first case to need a third
      # file reported "did not compile" with nothing saying which file was
      # missing.
      # **The runtime is compiled once per run, not 140 times.** `emit-c` copies
      # the same runtime C beside every program, and at -O2 it is 85% of each
      # arm's compile. With NTS_MEMORY_OBJECTS (a directory the parent makes
      # fresh for each run) every .c other than program.c is compiled to an
      # object named by the bytes of everything it could include -- every file
      # emit-c wrote except the program's own and the excluded CLI launcher and
      # host files -- plus the compiler and the flags, and linked as before.
      # In particular, main.c varies with module initialization but is not a
      # runtime input: it must not split otherwise identical runtime objects.
      # A runtime that included the program's
      # header would make that key wrong, so then nothing is reused.
      # write_standalone in tooling/cli/src/main.rs emits main.c and
      # nts_uv_host.c for --main. harness.c supplies both entry and draining,
      # so those two CLI sources are knowingly excluded. Reject a new host by
      # name rather than silently linking another loop into the measurement.
      # This single selection serves cached and uncached compilation: every
      # emitted .c is either compiled or accounted for here.
      # An LLVM build writes `program.ll` in `program.c`'s place.
      emitted_sources="$where/$program"
      for c in "$where"/*.c; do
        case "$(basename "$c")" in
          program.c|main.c|nts_uv_host.c) continue ;;
          *_host.c)
            echo "  $name: unknown CLI host source $(basename "$c")" >&2
            return 1 ;;
        esac
        emitted_sources="$emitted_sources $c"
      done
      sources="$where/$program"
      if [ -n "${NTS_MEMORY_OBJECTS:-}" ] && ! grep -qs '#include "program.h"' "$where"/nts_*; then
        inputs=$( { clang --version; echo "-O2 -DNTS_PROVIDER_RC -DNTS_COUNT_OPERATIONS"; (cd "$where" && find . -type f ! -name program.c ! -name program.ll ! -name program.h ! -name run ! -name main.c ! -name 'nts_uv_host.*' | LC_ALL=C sort | xargs sha256sum); } | sha256sum | cut -c1-32)
        for c in $emitted_sources; do
          [ "$c" = "$where/$program" ] && continue
          obj="$NTS_MEMORY_OBJECTS/$inputs-$(basename "$c" .c).o"
          if [ ! -f "$obj" ]; then
            clang -O2 -I"$where" -DNTS_PROVIDER_RC -DNTS_COUNT_OPERATIONS -c "$c" -o "$obj.$$" 2>/dev/null && mv -f "$obj.$$" "$obj"
          fi
          sources="$sources $obj"
        done
      else
        sources="$emitted_sources"
      fi
      # $sources is a list of paths without spaces, split on purpose.
      clang -O2 -I"$where" -o "$where/run" $sources \
            tooling/memory/harness.c -DNTS_PROVIDER_RC -DNTS_COUNT_OPERATIONS -lm 2>/dev/null || {
        echo "  $name: did not compile" >&2
        return 1
      }
      # Not `"$where/run"` bare. A case whose program *crashes* used to fail this
      # function without saying anything, and the loop below then skipped it
      # entirely -- so `global-array` segfaulted on a null module global and the
      # report simply had one fewer row than the suite had cases. A missing row
      # is the quietest way a check can not happen.
      out=$("$where/run") || {
        echo "  $name: the program exited $? without reporting" >&2
        return 1
      }
      echo "$out"
    }

    # Every case directory gets a row, whatever happened to it.
    short() {
      printf '%-20s %-4s %7s %7s %7s %6s %7s %6s   %s\n' \
        "$name" "$backend" "?" "?" "?" "--" "?" "?" "$1"
      fail=1
    }
    elided=$(measure elided -u NTS_RC_NAIVE) || { short "DID NOT RUN"; return; }
    naive=$(measure naive NTS_RC_NAIVE=1) || { short "DID NOT RUN under NTS_RC_NAIVE"; return; }

    read_num() { echo "$1" | tr ' ' '\n' | grep "^$2=" | cut -d= -f2; }
    a=$(( $(read_num "$elided" retains) + $(read_num "$elided" releases) ))
    n=$(( $(read_num "$naive" retains) + $(read_num "$naive" releases) ))
    leaked=$(read_num "$elided" leaked)
    answer=$(read_num "$elided" answer)
    naive_answer=$(read_num "$naive" answer)
    alloc=$(read_num "$elided" allocated)
    # The third counter, and the only one that is optional. A case says
    # `candidates N` in `expected` when it is *about* the cycle collector; the
    # rest say nothing and are not checked, because most of them would be
    # asserting a zero they never come near.
    cand=$(read_num "$elided" candidates)
    want_cand=$(grep '^candidates ' "$dir/expected" | awk '{print $2}')
    # The same for the deaths a release specialized by type finished itself,
    # in a case that is about which path its objects die by: `typed N`.
    typed=$(read_num "$elided" typed)
    want_typed=$(grep '^typed ' "$dir/expected" | awk '{print $2}')
    pairs=$(read_num "$elided" pair-deaths)
    want_pairs=$(grep '^pair-deaths ' "$dir/expected" | awk '{print $2}')
    # And for the most objects live at once, in a case about *when* a program
    # lets go of something: `peak N`. Every other column balances however late
    # that is.
    peak=$(read_num "$elided" peak)
    want_peak=$(grep '^peak ' "$dir/expected" | awk '{print $2}')
    # And what node answers to `work(1)`, in a case about a value that must
    # outlive something: `answer N`. The naive build counts with the same rules
    # for what holds a value, so a wrong rule gives both the same wrong answer.
    want_answer=$(grep '^answer ' "$dir/expected" | awk '{print $2}')
    # One `typed N` and one `peak N` at most, and N a count: anything else is
    # refused by name rather than compared, so a typo cannot pass as "not
    # checked".
    malformed=""
    for word in typed peak pair-deaths answer; do
      lines=$(grep -cE "^$word( |\$)" "$dir/expected" || true)
      if [ "$lines" -gt 1 ] ||
         { [ "$lines" -eq 1 ] && ! grep -qE "^$word [0-9]+\$" "$dir/expected"; }; then
        malformed=$word
      fi
    done
    ideal=$(grep '^ideal ' "$dir/expected" | awk '{print $2}')
    floor=$(grep '^allocated ' "$dir/expected" | awk '{print $2}')

    note=""
    # Elision that changes the answer is not elision.
    [ "$answer" = "$naive_answer" ] || { note="ANSWER CHANGED: $naive_answer -> $answer"; fail=1; }
    [ -z "$want_answer" ] || [ "$answer" = "$want_answer" ] ||
      { note="WRONG ANSWER: node gives $want_answer, this $answer"; fail=1; }
    [ "$leaked" = "0" ] || { note="LEAKED $leaked"; fail=1; }
    [ -n "$floor" ] || { note='no "allocated" line in expected'; fail=1; }
    [ -z "$malformed" ] || { note="malformed \"$malformed\" line in expected: want one \"$malformed N\""; fail=1; }
    # The two floors are not independent. Nothing on the frame has a count to
    # change, so an allocation floor of zero forces an operation floor of zero --
    # and six `expected` files said otherwise, because they were written when
    # every object in them was a heap object.
    [ -z "$note" ] && [ "$floor" = "0" ] && [ "$ideal" != "0" ] &&
      { note="expected contradicts itself: 0 allocations cannot need $ideal operations"; fail=1; }
    # Below a floor means the argument beside it is wrong, not the measurement.
    # Four ideals in this suite were too high before anyone noticed, and every one
    # was caught here rather than by reading them again.
    [ -z "$note" ] && [ "$a" -lt "$ideal" ] && { note="BELOW ideal -- the argument in expected is wrong"; fail=1; }
    [ -z "$note" ] && [ -n "$floor" ] && [ "$alloc" -lt "$floor" ] && { note="BELOW allocation floor -- the argument in expected is wrong"; fail=1; }
    if [ -z "$note" ]; then
      over=""
      [ "$a" -gt "$ideal" ] && over="$((a - ideal)) ops"
      [ -n "$floor" ] && [ "$alloc" -gt "$floor" ] && over="${over:+$over, }$((alloc - floor)) allocations"
      [ -n "$want_cand" ] && [ "$cand" -ne "$want_cand" ] &&
        over="${over:+$over, }$cand candidates against $want_cand"
      [ -n "$want_typed" ] && [ "$typed" -ne "$want_typed" ] &&
        over="${over:+$over, }$typed typed deaths against $want_typed"
      [ -n "$want_pairs" ] && [ "$pairs" -ne "$want_pairs" ] &&
        over="${over:+$over, }$pairs closed-pair deaths against $want_pairs"
      [ -n "$want_peak" ] && [ "$peak" -ne "$want_peak" ] &&
        over="${over:+$over, }$peak live at once against $want_peak"
      [ -n "$over" ] && { note="$over above"; fail=1; }
    fi

    ratio="--"
    [ "$n" -gt 0 ] && ratio=$(awk -v a="$a" -v n="$n" 'BEGIN { printf "%d%%", (n - a) * 100 / n }')
    printf '%-20s %-4s %7s %7s %7s %6s %7s %6s %6s   %s\n' \
      "$name" "$backend" "$n" "$a" "$ideal" "$ratio" "$alloc" "$floor" "${want_cand:+$cand}" "$note"
    if [ -n "${NTS_MEMORY_COUNTS:-}" ]; then
      echo "operations=$a naive=$n allocated=$alloc typed=$typed pair-deaths=$pairs candidates=$cand peak=$peak" > "$NTS_MEMORY_COUNTS"
    fi
  }
  one_case
  exit "$fail"
fi

fail=0
printf '%-20s %-4s %7s %7s %7s %6s %7s %6s %6s   %s\n' \
  case back naive actual ideal gone alloc floor cand ''
backends="c llvm"

jobs=${NTS_MEMORY_JOBS:-${NTS_GATE_JOBS:-$(n=$(nproc 2>/dev/null || echo 4); [ "$n" -gt 8 ] && echo 8 || echo "$n")}}
rows=$(mktemp -d)
NTS_MEMORY_OBJECTS=$(mktemp -d)
export NTS_MEMORY_OBJECTS
trap 'rm -rf "$rows" "$NTS_MEMORY_OBJECTS"' EXIT
self="$PWD/tooling/memory/run.sh"
# A case's row is written aside and renamed into place when the case has ended
# (with `.failed` beside it when it failed), so a worker killed half way leaves
# no row and is counted below as not measured -- a redirect creates the file
# before the command runs, and an empty row read as a measured case. xargs stops
# starting work when a worker dies by a signal and `set -e` would end this
# script silently there; it is reported instead and the accounting decides.
# Each worker holds one of the gate's tokens (token.sh; see "Tokens" in run.mjs).
# One job per case and backend, `<dir> <backend>` on each NUL-separated input.
for dir in tests/memory/*/; do
  for backend in $backends; do printf '%s\0%s\0' "$dir" "$backend"; done
done | xargs -0 -n 2 -P "$jobs" bash -c '
  self=$0; rows=$1; dir=$2; backend=$3
  name=$(basename "$dir")
  at="$rows/$name.$backend"
  if NTS_MEMORY_COUNTS="$at.counts" "$PWD/tooling/gate/token.sh" --case "$dir" --backend "$backend" -- \
       "$self" --case "$dir" "$backend" > "$at.row.part" 2> "$at.err"; then :; else : > "$at.failed"; fi
  mv "$at.row.part" "$at.row"
' "$self" "$rows" || echo "  a worker ended abnormally (xargs exited $?); the cases it held are not measured" >&2
seen=0
differ=""
for dir in tests/memory/*/; do
  name=$(basename "$dir")
  for backend in $backends; do
    at="$rows/$name.$backend"
    [ -f "$at.row" ] || continue
    seen=$((seen + 1))
    cat "$at.err" >&2
    cat "$at.row"
    [ -f "$at.failed" ] && fail=1
  done
  # The same program on two backends: a count that differs is the instrument's
  # or a backend's, never the argument's, so it is named here beside the
  # floors' own verdict (which the difference has already failed, since both
  # rows answer to one `expected`).
  if [ -s "$rows/$name.c.counts" ] && [ -s "$rows/$name.llvm.counts" ] &&
     ! cmp -s "$rows/$name.c.counts" "$rows/$name.llvm.counts"; then
    differ="$differ  $name: c $(cat "$rows/$name.c.counts"); llvm $(cat "$rows/$name.llvm.counts")
"
  fi
done
if [ -n "$differ" ]; then
  printf '\nThe backends count differently:\n%s' "$differ"
  fail=1
fi
# An empty loop is not a clean run: every case has a row on every backend, or
# this measured less than it says.
total=$(( $(ls -d tests/memory/*/ 2>/dev/null | wc -l) * $(echo $backends | wc -w) ))
if [ "$seen" -eq 0 ] || [ "$seen" -ne "$total" ]; then
  echo "  measured $seen of $total case-backend row(s)" >&2
  fail=1
fi


if [ "$fail" -ne 0 ]; then
  printf '\n\033[31mFAILED\033[0m: memory\n'
  exit 1
fi
printf '\n\033[32mgreen\033[0m: nothing leaked, no answer changed, every case at both floors on c and llvm\n'
