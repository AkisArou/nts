#!/system/bin/sh
# Run one suite on the device inside the bounds the desktop harness gives a
# JVM driver (`compiler/test-support/bounded_run.rs`), so a hang ends instead
# of stranding the device run. Pushed to the device and run there by
# `on-device.sh`:
#
#     sh hang-guard.sh <cpu-seconds> <window-seconds> <command> [args...]
#
# Neither bound is a wall-clock verdict, so neither fails a slow run:
#
# - **CPU.** The command runs under `ulimit -t`: a spin ends by SIGXCPU once it
#   has used its CPU seconds, however long that takes on a loaded device.
# - **No progress.** A program parked for good uses no CPU, which the first
#   bound never sees. Every 200 ms this samples the command's threads, leaving
#   out ART's own (its compiler, collector, daemons and binder threads, named
#   below), and ends the command once, for a whole window, every other thread
#   has slept and their CPU time has not moved. Load only stretches a window:
#   a thread that runs at all restarts it.
#
# The rule's known limit is the desktop's: a program thread given one of ART's
# names is left out. A program thread that exits takes its CPU time with it,
# which reads as a change and restarts the window; that only delays the end.
#
# Exit status: the command's own, or 124 when the guard ended it.
cpu=$1
window=$2
shift 2

# The soft limit sends SIGXCPU; the hard one, a second later, SIGKILLs a
# command that ignores it.
( ulimit -S -t "$cpu" && ulimit -H -t $((cpu + 1)) && exec "$@" ) &
pid=$!

# Centiseconds since boot, from the clock that keeps counting under load.
clock() {
  read -r up _ < /proc/uptime
  now=${up%.*}${up#*.}
}

# Whether every program thread sleeps, and their summed CPU ticks.
sample() {
  asleep=1
  used=0
  for task in /proc/"$pid"/task/*; do
    # The silencing redirection first: a thread that exits between the glob
    # and its read is ordinary, and mksh reports a failed `<` before a later
    # `2>` applies.
    read -r name 2>/dev/null < "$task/comm" || continue
    case "$name" in
      "Jit thread pool"|"Runtime worker"|"Signal Catcher"|"HeapTaskDaemon"|\
      "ReferenceQueueD"|"FinalizerDaemon"|"FinalizerWatchd"|"Profile Saver"|\
      "ADB-JDWP Connec"|Binder:*) continue ;;
    esac
    read -r stat 2>/dev/null < "$task/stat" || continue
    # The name in field 2 may hold spaces; everything after its `) ` is
    # space-separated, from the state (field 3) on.
    stat=${stat##*) }
    # shellcheck disable=SC2086
    set -- $stat
    case "$1" in S|Z) ;; *) asleep=0 ;; esac
    used=$((used + ${12} + ${13}))
  done
}

clock
quiet=$now
last=-1
while read -r stat 2>/dev/null < /proc/"$pid"/stat; do
  case "${stat##*) }" in Z*) break ;; esac
  sample
  clock
  if [ "$asleep" -eq 0 ] || [ "$used" -ne "$last" ]; then
    quiet=$now
    last=$used
  elif [ $((now - quiet)) -ge $((window * 100)) ]; then
    echo "hang guard: every thread but ART's own slept for ${window}s with no CPU used; ended $*" >&2
    kill -9 "$pid"
    wait "$pid"
    exit 124
  fi
  sleep 0.2
done
wait "$pid"
status=$?
# 128 + SIGXCPU, or + SIGKILL from the hard limit.
case "$status" in
  152|137) echo "cpu bound: ended with status $status at its ${cpu}s CPU limit, or killed: $*" >&2 ;;
esac
exit "$status"
