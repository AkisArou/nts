/* Exceptions. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* Rendered the way a person reading a crash needs it, which is not the way
 * `String(e)` would: this is the end of the program, so a thrown object prints
 * whatever the compiler could tell us about it and otherwise says plainly that
 * it was an object. */
/* The innermost landing, per environment: a throw is a lane-local event and an
 * environment is what a lane owns. */
void nts_landing_push(NtsLanding *landing) {
  if (!landing) {
    return;
  }
  landing->previous = nts_env->landing;
  landing->thrown = nts_value_of_undefined();
  landing->detail = NULL;
  nts_env->landing = landing;
}

void nts_landing_pop(NtsLanding *landing) {
  if (landing && nts_env->landing == landing) {
    nts_env->landing = landing->previous;
  }
}

NtsValue nts_landing_thrown(const NtsLanding *landing) {
  return landing ? nts_value_load(&landing->thrown) : nts_value_of_undefined();
}

const NtsString *nts_landing_detail(const NtsLanding *landing) {
  return landing ? landing->detail : NULL;
}

/* A raise in flight, which is the *other* way a throw leaves a function.
 *
 * `nts_uncaught` ends the program and `NtsLanding` jumps past frames. This
 * does neither: `nts_raise` records the value and returns, the compiled
 * function returns normally straight afterwards, and its caller tests
 * `nts_raising` and branches. Every frame between the throw and the handler is
 * left by an ordinary `return`, so the releases reference counting put on those
 * edges all run -- which is the whole reason this exists beside a `jmp_buf`
 * that would be shorter.
 *
 * **One slot, not a stack.** A raise is in flight between the `nts_raise` that
 * records it and the check that takes it, and there is exactly one compiled
 * frame returning in between. It cannot nest: a second raise would have to come
 * from code running while the first is in flight, and nothing runs there.
 *
 * Per environment for the reason a landing is: a throw is a lane-local event.
 * In the cold half of the struct beside `landing`, because a program with no
 * `try` around a call never touches it. */
void nts_raise(NtsValue value) {
  nts_env->raised = value;
  nts_env->raising = 1;
}

int nts_raising(void) { return nts_env->raising; }

/* Take it, which is what a handler does on entry: the value is the handler's
 * now and leaving the flag set would make the next check fire on a raise that
 * has already been handled. */
NtsValue nts_raise_take(void) {
  NtsValue value = nts_value_load(&nts_env->raised);
  nts_env->raised = nts_value_of_undefined();
  nts_env->raising = 0;
  return value;
}

const char *nts_thrown_class(NtsValue value) {
  if (!NTS_TAG_IS_MANAGED(nts_value_tag(value))) {
    return NULL;
  }
  const NtsHeader *object = nts_value_reference(value);
  return object && object->descriptor ? object->descriptor->name : NULL;
}
