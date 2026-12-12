// A waited child keeps its original streams and exit cause. Only the private
// observation file carries wait4's rusage; no /proc sampling or policy lives
// here.
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <spawn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/prctl.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

static volatile sig_atomic_t child_pid;
extern char **environ;

static void forward(int signal) {
  if (child_pid > 0)
    kill(child_pid, signal);
}

static double seconds(struct timespec value) {
  return (double)value.tv_sec + (double)value.tv_nsec / 1000000000.0;
}

static double cpu_seconds(struct timeval value) {
  return (double)value.tv_sec + (double)value.tv_usec / 1000000.0;
}

int main(int argc, char **argv) {
  const char *receipt = NULL;
  if (argc >= 3 && !strcmp(argv[1], "--counted")) {
    receipt = argv[2];
    if (strlen(receipt) != 36 || strspn(receipt, "0123456789abcdef-") != 36)
      return 125;
    argc -= 2;
    argv += 2;
  }
  if (argc < 4 || argv[2][0] != '-' || argv[2][1] != '-' || argv[2][2]) {
    fputs("phase observation: expected <report> -- <command> [arguments]\n",
          stderr);
    return 125;
  }
  int report = open(argv[1], O_CREAT | O_EXCL | O_WRONLY | O_CLOEXEC, 0600);
  struct timespec start, end;
  clock_gettime(CLOCK_MONOTONIC, &start);
  sigset_t signals, previous;
  sigemptyset(&signals);
  sigaddset(&signals, SIGTERM);
  sigaddset(&signals, SIGINT);
  sigaddset(&signals, SIGHUP);
  sigprocmask(SIG_BLOCK, &signals, &previous);
  // The spawn owner reports launch failure directly, without another error
  // pipe or a copy of the observer's address space. The report is CLOEXEC;
  // only this observer can keep it open or publish waited accounting.
  posix_spawnattr_t attributes;
  int error = posix_spawnattr_init(&attributes);
  if (error) {
    errno = error;
    perror("phase observation: spawn attributes");
    return 125;
  }
  short flags = POSIX_SPAWN_SETSIGMASK;
  error = posix_spawnattr_setsigmask(&attributes, &previous);
  if (!error && receipt) {
    // The launcher keeps perf alive through timeout's TERM grace period.
    // The target starts with the usual TERM disposition in the same group.
    sigset_t defaults;
    sigemptyset(&defaults);
    sigaddset(&defaults, SIGTERM);
    error = posix_spawnattr_setsigdefault(&attributes, &defaults);
    flags |= POSIX_SPAWN_SETSIGDEF;
  }
  if (!error)
    error = posix_spawnattr_setflags(&attributes, flags);
  pid_t child = 0;
  int exec_error = error ? error
                         : posix_spawnp(&child, argv[3], NULL, &attributes,
                                        argv + 3, environ);
  posix_spawnattr_destroy(&attributes);
  if (exec_error)
    child = 0;
  child_pid = child;
  struct sigaction action = {.sa_handler = forward};
  sigemptyset(&action.sa_mask);
  sigaction(SIGTERM, &action, NULL);
  sigaction(SIGINT, &action, NULL);
  sigaction(SIGHUP, &action, NULL);
  sigprocmask(SIG_SETMASK, &previous, NULL);
  int status = 0;
  struct rusage usage = {0};
  pid_t waited = 0;
  if (!exec_error) {
    do {
      waited = wait4(child, &status, 0, &usage);
    } while (waited < 0 && errno == EINTR);
    if (waited != child) {
      perror("phase observation: wait4");
      return 125;
    }
  }
  child_pid = 0;
  clock_gettime(CLOCK_MONOTONIC, &end);
  if (report >= 0) {
    char identity[96] = "";
    if (receipt)
      snprintf(identity, sizeof(identity),
               ",\"receipt\":\"%s\",\"waited_pid\":%d", receipt, waited);
    dprintf(report,
            "{\"version\":1,\"cpu_measure\":\"wait4-rusage-v1\","
            "\"pid\":%d,\"wall_s\":%.9f,\"user_s\":%.6f,\"sys_s\":%.6f,"
            "\"exit\":%d,\"signal\":%d,\"exec_errno\":%d%s}\n",
            child, seconds(end) - seconds(start), cpu_seconds(usage.ru_utime),
            cpu_seconds(usage.ru_stime),
            !exec_error && WIFEXITED(status) ? WEXITSTATUS(status) : -1,
            WIFSIGNALED(status) ? WTERMSIG(status) : 0, exec_error, identity);
    close(report);
  }
  if (exec_error)
    return 127;
  if (WIFSIGNALED(status)) {
    int cause = WTERMSIG(status);
    // The child's death already reached the core-dump handler once. A pipe
    // core_pattern starts that handler for every core signal whatever
    // RLIMIT_CORE says, and the parent waits for it; only a non-dumpable
    // process skips it. Set here, not earlier: a non-dumpable process's /proc
    // entries become root's, and samplers read this one while it waits.
    prctl(PR_SET_DUMPABLE, 0, 0, 0, 0);
    signal(cause, SIG_DFL);
    raise(cause);
    return 128 + cause;
  }
  return WEXITSTATUS(status);
}
