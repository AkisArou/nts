/* Process host. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* ---------------------------------------------------------- command line */

/* What `main` handed over, or a negative count when nothing did. Written once
 * before module evaluation and read after, so it needs no synchronization.
 * Wide on Windows, where `main` is `wmain`, as node's is: the CRT splits the
 * line, and the narrow `argv` would be in the ANSI code page. */
static int nts_captured_argc = -1;
static NtsCommandLineChar **nts_captured_argv;

void nts_command_line_capture(int argc, NtsCommandLineChar **argv) {
  nts_captured_argc = argc < 0 || argv == NULL ? 0 : argc;
  nts_captured_argv = argv;
}

bool nts_command_line_captured(void) { return nts_captured_argc >= 0; }

#if defined(_WIN32)
/* One wide argument as a string. Node's `wmain` converts each with
 * `WideCharToMultiByte(CP_UTF8)`, which writes U+FFFD for a lone surrogate,
 * and decodes the UTF-8 again: the well-formed string of the same units, made
 * here without the UTF-8 in between. */
static NtsString *nts_command_line_string(const wchar_t *text) {
  NtsString *units =
      nts_str_alloc((const uint16_t *)text, (uint32_t)wcslen(text));
  if (nts_str_is_well_formed(units)) {
    return units;
  }
  NtsString *formed = nts_str_to_well_formed(units);
  nts_release((NtsHeader *)units);
  return formed;
}

/* `GetModuleFileNameW`, grown until the path fits: libuv's `uv_exepath`, which
 * answers node's `execPath`, reads it the same way. */
static NtsString *nts_exec_path(void) {
  DWORD capacity = MAX_PATH;
  for (;;) {
    wchar_t *path = (wchar_t *)nts_heap_alloc(capacity * sizeof(wchar_t), 0);
    if (path == NULL) {
      return nts_string_from_utf8("", 0);
    }
    DWORD length = GetModuleFileNameW(NULL, path, capacity);
    if (length == 0) {
      nts_heap_free(path);
      return nts_string_from_utf8("", 0);
    }
    if (length < capacity) {
      NtsString *answer = nts_command_line_string(path);
      nts_heap_free(path);
      return answer;
    }
    nts_heap_free(path);
    capacity *= 2;
  }
}
#else
static NtsString *nts_command_line_string(const char *text) {
  return nts_string_from_utf8(text, strlen(text));
}

/* The executable's resolved path. Linux and Darwin read it as libuv's
 * `uv_exepath` does for node's `execPath`: `/proc/self/exe`, and
 * `_NSGetExecutablePath` resolved. Anywhere else the answer is nts's own,
 * `argv[0]` resolved against the working directory. */
static NtsString *nts_exec_path(void) {
#if defined(__linux__)
  size_t capacity = 256;
  for (;;) {
    char *path = (char *)nts_heap_alloc(capacity, 0);
    if (path == NULL) {
      return nts_string_from_utf8("", 0);
    }
    ssize_t length = readlink("/proc/self/exe", path, capacity);
    if (length < 0) {
      nts_heap_free(path);
      return nts_string_from_utf8("", 0);
    }
    if ((size_t)length < capacity) {
      NtsString *answer = nts_string_from_utf8(path, (size_t)length);
      nts_heap_free(path);
      return answer;
    }
    nts_heap_free(path);
    capacity *= 2;
  }
#else
  char *resolved = NULL;
#if defined(__APPLE__)
  uint32_t size = 0;
  _NSGetExecutablePath(NULL, &size);
  char *raw = (char *)nts_heap_alloc(size + 1u, 0);
  if (raw != NULL && _NSGetExecutablePath(raw, &size) == 0) {
    resolved = realpath(raw, NULL);
  }
  nts_heap_free(raw);
#else
  if (nts_captured_argc > 0) {
    resolved = realpath(nts_captured_argv[0], NULL);
  }
#endif
  if (resolved == NULL) {
    return nts_string_from_utf8("", 0);
  }
  NtsString *answer = nts_string_from_utf8(resolved, strlen(resolved));
  nts_heap_free(resolved);
  return answer;
#endif
}
#endif

/* `[execPath, argv[0], argv[1], ...]`: node's `FixupArgsForSEA` repeats
 * `argv[0]` in slot 1, where a script's path would be, and the first slot
 * becomes `execPath`. An `argv` with no program name still gets both slots,
 * the second empty. */
static void nts_command_line_make_arguments(NtsArray **argv,
                                            NtsString **argv0) {
  int count = nts_captured_argc;
  uint32_t length = (uint32_t)(count > 0 ? count : 1) + 1u;
  NtsArray *answer = nts_array_new(&nts_desc_ref_acyclic, (double)length);
  NTS_ITEMS(answer, NtsHeader *)[0] = nts_exec_path();
  NtsString *invoked = count > 0 && nts_captured_argv[0] != NULL
                           ? nts_command_line_string(nts_captured_argv[0])
                           : nts_string_from_utf8("", 0);
  NTS_ITEMS(answer, NtsHeader *)[1] = invoked;
  for (int index = 1; index < count; index++) {
    NTS_ITEMS(answer, NtsHeader *)
    [index + 1] = nts_command_line_string(nts_captured_argv[index]);
  }
  nts_retain((NtsHeader *)invoked);
  *argv0 = invoked;
  *argv = answer;
}

/* All three at once, on the first read of any: one measurement of what the
 * environment now holds by design. */
static void nts_command_line_make(void) {
  if (nts_env->command_line_argv != NULL) {
    return;
  }
  if (nts_captured_argc < 0) {
    fprintf(stderr,
            NTS_REFUSED "the command line was read where no `main` captured "
                        "it: a library's process is its host's, which may "
                        "call nts_command_line_capture\n");
    abort();
  }
  size_t before = nts_live_count();
  nts_command_line_make_arguments(&nts_env->command_line_argv,
                                  &nts_env->command_line_argv0);
  nts_env->command_line_exec_argv = nts_array_new(&nts_desc_ref_acyclic, 0);
  size_t held = nts_live_count() - before;
  nts_env->command_line_held = held;
  nts_env->permanent += held;
}

static void nts_command_line_release(NtsEnvironment *environment) {
  if (environment->command_line_argv == NULL) {
    return;
  }
  nts_release((NtsHeader *)environment->command_line_argv);
  nts_release((NtsHeader *)environment->command_line_argv0);
  nts_release((NtsHeader *)environment->command_line_exec_argv);
  environment->command_line_argv = NULL;
  environment->command_line_argv0 = NULL;
  environment->command_line_exec_argv = NULL;
  environment->permanent -= environment->command_line_held;
  environment->command_line_held = 0;
}

NtsArray *nts_command_line_argv(void) {
  nts_command_line_make();
  nts_retain((NtsHeader *)nts_env->command_line_argv);
  return nts_env->command_line_argv;
}

NtsString *nts_command_line_argv0(void) {
  nts_command_line_make();
  nts_retain((NtsHeader *)nts_env->command_line_argv0);
  return nts_env->command_line_argv0;
}

NtsArray *nts_command_line_exec_argv(void) {
  nts_command_line_make();
  nts_retain((NtsHeader *)nts_env->command_line_exec_argv);
  return nts_env->command_line_exec_argv;
}

void nts_enter(void) { nts_env->depth++; }

void nts_leave(void) {
  if (nts_env->depth == 0) {
    fprintf(stderr, "nts: unbalanced nts_leave\n");
    abort();
  }
  nts_env->depth--;
  if (nts_env->depth != 0) {
    return;
  }
  /* A host that supplied `enqueue_microtask` checkpoints for us. */
  if (nts_env->host_installed && nts_env->host.enqueue_microtask) {
    return;
  }
  nts_process_ticks_and_rejections();
}

void nts_checkpoint(void) {
  /* The same opt-out `nts_leave` makes, for the same reason: a host that
   * supplied `enqueue_microtask` owns checkpointing, and draining here would
   * be a second ordering beside its one. */
  if (nts_env->host_installed && nts_env->host.enqueue_microtask) {
    return;
  }
  nts_process_ticks_and_rejections();
}

void nts_host_checkpoint_end(void) {
  if (!(nts_env->host_installed && nts_env->host.enqueue_microtask)) {
    fprintf(stderr, "nts: nts_host_checkpoint_end from a host that does not "
                    "own checkpointing; such a host calls nts_checkpoint\n");
    abort();
  }
  bool previous = nts_env->checkpoint_active;
  nts_env->checkpoint_active = true;
  nts_finish_checkpoint(previous);
}

void nts_task_run(NtsTask task) {
  nts_enter();
  task.run(task.state);
  nts_leave();
}

void nts_pending_begin(void) {
  if (!nts_is_owner_thread()) {
    fprintf(stderr, "nts: an operation began off the owning thread\n");
    abort();
  }
  nts_env->pending++;
  if (nts_env->host_installed && nts_env->host.pending) {
    nts_env->host.pending(nts_env->host.state, 1);
  }
}

void nts_pending_end(void) {
  if (!nts_is_owner_thread()) {
    fprintf(stderr, "nts: an operation ended off the owning thread\n");
    abort();
  }
  if (nts_env->pending == 0) {
    fprintf(stderr, "nts: an operation ended that never began\n");
    abort();
  }
  nts_env->pending--;
  if (nts_env->host_installed && nts_env->host.pending) {
    nts_env->host.pending(nts_env->host.state, -1);
  }
}

uint32_t nts_pending_count(void) { return nts_env->pending; }

bool nts_is_owner_thread(void) {
  return !nts_env->host_installed || !nts_env->host.is_owner_thread ||
         nts_env->host.is_owner_thread(nts_env->host.state);
}

NtsPromiseJoinResult nts_promise_join(NtsPromise *promise) {
  if (!nts_is_owner_thread()) {
    return NTS_JOIN_WRONG_THREAD;
  }
  /* **Joining is handling it**, and the promise has to be marked before the
     checkpoint below: a join on a rejected promise reads the reason back, which
     is an observation, and the checkpoint inside this loop would otherwise
     report it as unhandled and end the process before the join could return
     `NTS_JOIN_REJECTED`. That is not hypothetical -- it is what happened to
     `promise_join.c`'s own rejection arm the hour the report was added, which
     is why this function no longer takes a `const` promise: it observes one. */
  promise->handled = true;
  if (nts_env->depth || nts_env->checkpoint_active || nts_env->join_active) {
    return NTS_JOIN_REENTRANT;
  }
  nts_env->join_active = true;
  NtsPromiseJoinResult result;
  for (;;) {
    nts_checkpoint();
    double settled = nts_promise_state(promise);
    if (settled != NTS_PROMISE_PENDING) {
      result = settled == NTS_PROMISE_FULFILLED ? NTS_JOIN_FULFILLED
                                                : NTS_JOIN_REJECTED;
      break;
    }
    if (!nts_env->host_installed || !nts_env->host.pump_one) {
      result = NTS_JOIN_UNSUPPORTED;
      break;
    }
    NtsHostPumpResult pumped = nts_env->host.pump_one(nts_env->host.state);
    if (pumped == NTS_HOST_PUMP_TURN) {
      continue;
    }
    // The last turn can settle the promise and still report no live work.
    nts_checkpoint();
    settled = nts_promise_state(promise);
    result = settled == NTS_PROMISE_FULFILLED  ? NTS_JOIN_FULFILLED
             : settled == NTS_PROMISE_REJECTED ? NTS_JOIN_REJECTED
             : pumped == NTS_HOST_PUMP_BUSY    ? NTS_JOIN_REENTRANT
                                               : NTS_JOIN_PENDING;
    break;
  }
  nts_env->join_active = false;
  return result;
}

/* Posting is thin, and these exist for the assertion and the contract note
 * rather than for the indirection. */
void nts_post_task(NtsTask task) {
  nts_require_host("nts_post_task");
  nts_env->host.post_task(nts_env->host.state, task);
}

/* The delay every host is given: whole milliseconds, not negative, and small
 * enough to convert.
 *
 * Here rather than in each host, because it is the *contract* and not a host's
 * business -- and because leaving it to each host produced two hosts that
 * ordered the same program differently. `setTimeout(a, 1.5)` before
 * `setTimeout(b, 1.0)` ran `b` then `a` on the deterministic host, whose clock
 * is a `double`, and `a` then `b` on libuv, where both became one millisecond
 * and the tie broke by creation order. Opposite answers to the same program,
 * which is the shape of a contract bug rather than a host quirk: milliseconds
 * are the unit every platform can schedule in, so the runtime says so once.
 *
 * Truncated rather than rounded, because that is what a millisecond timer does
 * everywhere -- node included, at its own libuv boundary.
 *
 * A negative or NaN delay is zero: you cannot ask for less than "as soon as
 * possible", and the comparison is written so NaN takes that branch rather
 * than reaching a host's integer conversion, where it is undefined behaviour.
 * The ceiling is there for the same reason, and 2^53 is where a `double` stops
 * counting whole numbers. Anything a *profile* wants -- node's one-millisecond
 * floor, its 2^31 ceiling, its three warnings -- sits on top of this. */
double nts_delay(double delay_ms) {
  if (!(delay_ms > 0.0)) {
    return 0.0;
  }
  if (delay_ms > 9007199254740991.0) {
    return 9007199254740991.0;
  }
  return trunc(delay_ms);
}

NtsTimerId nts_post_delayed(NtsTask task, double delay_ms, bool repeating) {
  nts_require_host("nts_post_delayed");
  return nts_env->host.post_delayed(nts_env->host.state, task,
                                    nts_delay(delay_ms), repeating);
}

void nts_cancel_delayed(NtsTimerId id) {
  nts_require_host("nts_cancel_delayed");
  nts_env->host.cancel_delayed(nts_env->host.state, id);
}

/* The one entry point that is safe off-thread. Everything a platform completes
 * on its own thread -- OkHttp, URLSession, WinHTTP, libuv's file pool -- comes
 * home through here before it may touch the heap. */
void nts_post_from_any_thread(NtsTask task) {
  nts_require_host("nts_post_from_any_thread");
  nts_env->host.post_from_any_thread(nts_env->host.state, task);
}
