/* Promises. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* --- Promises --------------------------------------------------------------
 *
 * Ordering is the whole substance here: reactions run in subscription order,
 * on the microtask queue, and never inline. Everything else is bookkeeping.
 */

static const uint32_t nts_reaction_offsets[] = {
    (uint32_t)offsetof(NtsReaction, state),
    (uint32_t)offsetof(NtsReaction, next),
};

/* A reaction's and a promise's owned edges, as the compiler emits them for a
 * layout of its own (`NtsDescriptor::release_fields`): one function releases
 * them when the count reaches zero and its twin hands the same slots to the
 * collector, so trial deletion sees exactly what destruction gives up. Every
 * `await` destroys a promise, and the generic walk -- the descriptor's offset
 * table, then the erased table, each through a visitor -- was a quarter of
 * `event-loop-promises`' instructions. Neither reads anything but its own
 * slots, and both give up managed references only: a handle in a promise's
 * value is its foreign edge, which `nts_promise_release_foreign` clears and
 * gives back when the block is freed. */
static void nts_reaction_release_fields(NtsHeader *object) {
  NtsReaction *reaction = (NtsReaction *)object;
  nts_release(reaction->state);
  nts_release((NtsHeader *)reaction->next);
}

static void nts_reaction_trace_fields(NtsHeader *object,
                                      void (*visit)(NtsHeader *)) {
  NtsReaction *reaction = (NtsReaction *)object;
  if (reaction->state) {
    visit(reaction->state);
  }
  if (reaction->next) {
    visit((NtsHeader *)reaction->next);
  }
}

static void nts_promise_release_fields(NtsHeader *object) {
  NtsPromise *promise = (NtsPromise *)object;
  nts_release((NtsHeader *)promise->reactions);
  /* The tag check gives Clang a short exit for scalar promises before the
   * managed-tag dispatch. Only the managed arm reads the payload. */
  if (NTS_TAG_IS_MANAGED(nts_value_tag(promise->value))) {
    nts_release(nts_value_reference(nts_value_load(&promise->value)));
  }
}

static void nts_promise_trace_fields(NtsHeader *object,
                                     void (*visit)(NtsHeader *)) {
  NtsPromise *promise = (NtsPromise *)object;
  if (promise->reactions) {
    visit((NtsHeader *)promise->reactions);
  }
  nts_visit_managed(&promise->value, visit);
}

/* A promise's one foreign edge: a handle it was settled with, in its value
 * slot, which is cleared before the handle is given back. The descriptor names
 * no erased table, so freeing a promise -- at a count of zero or found white by
 * the collector -- asks this rather than walking every table for one slot. */
static void nts_promise_release_foreign(NtsHeader *object) {
  nts_release_handle_slot(&((NtsPromise *)object)->value, 0);
}

/* Cyclic, both of them: a reaction's state is an async frame, and a frame can
 * hold the promise it will settle. That is an ordinary cycle and the collector
 * has to be able to see it. */
static const NtsDescriptor nts_desc_reaction = {
    .kind = NTS_KIND_OBJECT,
    .size = (uint32_t)sizeof(NtsReaction),
    .references = 2u,
    .cyclic = 1u,
    .offsets = nts_reaction_offsets,
    .name = "Reaction",
    .element = NTS_ARRAY_UNKNOWN,
    .release_fields = nts_reaction_release_fields,
    .trace_fields = nts_reaction_trace_fields,
};

/* The settlement payload is *not* here: it is an erased slot, which the
 * promise's own release, trace and foreign functions name. Listing it here
 * would make a walk over this table visit it as a pointer. */
static const uint32_t nts_promise_offsets[] = {
    (uint32_t)offsetof(NtsPromise, reactions),
};

static const NtsDescriptor nts_desc_promise = {
    .kind = NTS_KIND_OBJECT,
    .size = (uint32_t)sizeof(NtsPromise),
    .references = 1u,
    .cyclic = 1u,
    .offsets = nts_promise_offsets,
    .name = "Promise",
    .element = NTS_ARRAY_UNKNOWN,
    .to_string = nts_promise_to_string,
    .release_fields = nts_promise_release_fields,
    .trace_fields = nts_promise_trace_fields,
    .release_foreign = nts_promise_release_foreign,
};

bool nts_is_promise(NtsValue value) {
  if (!NTS_TAG_IS_MANAGED(nts_value_tag(value))) {
    return false;
  }
  const NtsHeader *object = nts_value_reference(value);
  return object && object->descriptor == &nts_desc_promise;
}

NtsPromise *nts_promise_new(void) {
  return (NtsPromise *)nts_object_new(&nts_desc_promise);
}

static void nts_promise_require_owner(const char *what) {
  if (!nts_is_owner_thread()) {
    /* A capability adapter resolving straight from its completion thread.
     * OkHttp, URLSession, WinHTTP and libuv's file pool all complete on a
     * thread the runtime does not own, and settling a promise is a heap
     * mutation -- so this is a data race that would usually appear to work.
     * The completion has to come home to the owner thread first. */
    fprintf(stderr, "nts: %s from a thread that does not own the runtime\n",
            what);
    abort();
  }
}

/* Give back a reaction whose state and successor have both been taken. The
 * list it was unlinked from held its only count, so with nothing left to
 * release its block goes straight back. One the collector has hold of takes the
 * general way. */
static inline void nts_reaction_retire(NtsReaction *reaction) {
  NtsHeader *object = &reaction->header;
  if (__builtin_expect(object->reserved != 1 ||
                           (object->flags & (NTS_DYING | NTS_BUFFERED)) != 0,
                       0)) {
    nts_release(object);
    return;
  }
#ifdef NTS_COUNT_OPERATIONS
  nts_env->releases++;
#endif
  object->reserved = 0;
  nts_env->reclaimed++;
  nts_free_block(object);
}

/* Hand every reaction to the microtask queue, oldest subscription first.
 *
 * The chain is newest-first because subscribing prepends, so it is reversed
 * here. Reversing costs one walk and happens once; keeping a tail pointer
 * would cost the collector a second reference to every reaction. */
static void nts_promise_schedule(NtsPromise *promise) {
  NtsReaction *reaction = promise->reactions;
  promise->reactions = 0;
  NtsReaction *ordered = 0;
  while (reaction) {
    NtsReaction *next = reaction->next;
    reaction->next = ordered;
    ordered = reaction;
    reaction = next;
  }
  while (ordered) {
    NtsReaction *next = ordered->next;
    ordered->next = 0;
    NtsTask task;
    task.run = ordered->run;
    task.drop = ordered->drop;
    task.state = ordered->state;
    nts_enqueue_microtask(task);
    /* The queue holds the state now; the reaction object itself is done. */
    ordered->state = 0;
    nts_reaction_retire(ordered);
    ordered = next;
  }
}

static void nts_promise_settle(NtsPromise *promise, uint8_t state) {
  promise->state = state;
  nts_promise_schedule(promise);
}

/* The tag a reference should carry, read from what it actually is. */
uint32_t nts_tag_of_reference(const NtsHeader *object) {
  if (!object) {
    return NTS_TAG_OBJECT;
  }
  switch (object->descriptor->kind) {
  case NTS_KIND_STRING:
    return NTS_TAG_STRING;
  case NTS_KIND_SYMBOL:
    return NTS_TAG_SYMBOL;
  case NTS_KIND_BIGINT:
    return NTS_TAG_BIGINT;
  default:
    /* A closure answers `"function"` and is not distinguishable here: its kind
     * is `NTS_KIND_OBJECT` like any other, and the tag it carries comes from
     * the compiler, which knows. This function is for the values that arrive
     * without one. */
    return NTS_TAG_OBJECT;
  }
}

/* Every fulfilment is the same store. The helpers differ only in the tag they
 * know at compile time, and `nts_promise_fulfill_value` is the one that does
 * not know it and is told. */
static void nts_promise_fulfill(NtsPromise *promise, NtsValue value) {
  /* A handle included, which the promise's death gives back as any container
   * does -- unreached while a promise boxes a handle. */
  nts_value_retain(value);
  promise->value = value;
  nts_promise_settle(promise, NTS_PROMISE_FULFILLED);
}

void nts_promise_fulfill_void(NtsPromise *promise) {
  nts_promise_require_owner("nts_promise_fulfill_void");
  if (promise->state != NTS_PROMISE_PENDING) {
    return;
  }
  nts_promise_fulfill(promise, nts_value_of_undefined());
}

void nts_promise_fulfill_number(NtsPromise *promise, double number) {
  nts_promise_require_owner("nts_promise_fulfill_number");
  if (promise->state != NTS_PROMISE_PENDING) {
    return;
  }
  nts_promise_fulfill(promise, nts_value_of_number(number));
}

/* Its own tag, since a promise read as `unknown` answers with it. */
void nts_promise_fulfill_boolean(NtsPromise *promise, bool boolean) {
  nts_promise_require_owner("nts_promise_fulfill_boolean");
  if (promise->state != NTS_PROMISE_PENDING) {
    return;
  }
  nts_promise_fulfill(promise, nts_value_of_boolean(boolean));
}

void nts_promise_fulfill_tagged(NtsPromise *promise, NtsHeader *object,
                                uint32_t tag, uint32_t absent) {
  nts_promise_require_owner("nts_promise_fulfill_tagged");
  if (promise->state != NTS_PROMISE_PENDING) {
    return;
  }
  nts_promise_fulfill(promise,
                      nts_value_of_reference(object, object ? tag : absent));
}

/* For a caller that has a reference and does not know which kind.
 *
 * The derivation is two comparisons and it is here rather than in the fulfil
 * path, so a caller that *does* know -- the compiler, always -- calls
 * `nts_promise_fulfill_tagged` and pays nothing. Without deriving somewhere, a
 * promise fulfilled with a string, raced, then awaited as `unknown` would
 * answer `typeof` with "object". */
void nts_promise_fulfill_reference(NtsPromise *promise, NtsHeader *object) {
  uint32_t tag = nts_tag_of_reference(object);
  nts_promise_fulfill_tagged(promise, object, tag, tag);
}

static void nts_promise_validate_value(NtsValue value) {
  uint32_t tag = nts_value_tag(value);
  if (tag > NTS_TAG_NULL && !NTS_TAG_IS_HANDLE(tag) && tag != NTS_TAG_BIGINT) {
    fprintf(stderr, "nts: settled a promise with an unknown value tag\n");
    abort();
  }
}

void nts_promise_fulfill_value(NtsPromise *promise, NtsValue value) {
  nts_promise_require_owner("nts_promise_fulfill_value");
  if (promise->state != NTS_PROMISE_PENDING) {
    return;
  }
  nts_promise_validate_value(value);
  nts_promise_fulfill(promise, value);
}

/* Both rejection entry points arrive here after owner/state checks. Store the
 * exact tagged value once; a reference is owned through the erased slot. */
static void nts_promise_reject_store(NtsPromise *promise, NtsValue reason) {
  /* Asked **before** settling, because settling consumes the list: it reverses
     the reactions into subscription order and queues them, leaving `reactions`
     null whether or not there were any. */
  bool listened = promise->reactions != 0 || promise->handled;
  nts_value_retain(reason);
  promise->value = reason;
  nts_promise_settle(promise, NTS_PROMISE_REJECTED);
  if (!listened) {
    nts_rejection_candidate(promise);
  }
}

void nts_promise_reject(NtsPromise *promise, NtsHeader *reason) {
  nts_promise_require_owner("nts_promise_reject");
  if (promise->state != NTS_PROMISE_PENDING) {
    return;
  }
  nts_promise_reject_store(
      promise,
      reason ? nts_value_of_reference(reason, nts_tag_of_reference(reason))
             : nts_value_of_undefined());
}

/* Whether the promise keeps the reaction. A settled one queues it instead. By
 * address, so that nothing of the task is carried across the allocation. */
static inline bool nts_promise_keep(NtsPromise *promise,
                                    const NtsTask *reaction) {
  /* Before the settled test, so that subscribing to an *already rejected*
     promise handles it: that is the `p.catch(...)` written on the line after
     the rejection, and it is inside the same turn. */
  promise->handled = true;
  if (promise->state != NTS_PROMISE_PENDING) {
    /* Settled already -- but still a microtask, not an inline call. Running it
     * here would resolve one tick early, and the difference is observable
     * through interleaving with any other pending promise. */
    nts_enqueue_microtask(*reaction);
    return false;
  }
  NtsReaction *entry = (NtsReaction *)nts_object_new(&nts_desc_reaction);
  entry->run = reaction->run;
  entry->drop = reaction->drop;
  entry->state = (NtsHeader *)reaction->state;
  entry->next = promise->reactions;
  promise->reactions = entry;
  return true;
}

void nts_promise_subscribe(NtsPromise *promise, NtsTask reaction) {
  nts_promise_require_owner("nts_promise_subscribe");
  nts_promise_keep(promise, &reaction);
}

/* The state's count moves from the running job to the reaction. The state
 * holds the promise, so the move can close a cycle, state to promise to
 * reaction to state, and take away the last reference from outside it. No
 * count falls, so the move offers the state to the collector as a decrement
 * would, and polls as one does: a program that abandons frames in a loop may
 * reach no checkpoint. Nothing here is read after the poll, which can free all
 * three. A settled promise hands the state to the queue, which is outside every
 * cycle. */
void nts_promise_suspend(NtsPromise *promise, NtsTask suspended) {
  nts_promise_require_owner("nts_promise_suspend");
  if (!nts_promise_keep(promise, &suspended)) {
    return;
  }
#ifdef NTS_PROVIDER_RC
  NtsHeader *state = (NtsHeader *)suspended.state;
  /* A loop of awaits finds its frame a candidate already, and it stays one
   * until a collection looks at it. */
  if (__builtin_expect(nts_color(state) != NTS_PURPLE, 0)) {
    nts_possible_root(state);
    nts_maybe_collect();
  }
#endif
}

double nts_promise_number(const NtsPromise *promise) {
  if (promise->state != NTS_PROMISE_FULFILLED ||
      nts_value_tag(promise->value) != NTS_TAG_NUMBER) {
    fprintf(stderr,
            "nts: read a number from a promise holding something else\n");
    abort();
  }
  return nts_value_number(promise->value);
}

bool nts_promise_boolean(const NtsPromise *promise) {
  if (promise->state != NTS_PROMISE_FULFILLED ||
      nts_value_tag(promise->value) != NTS_TAG_BOOLEAN) {
    fprintf(stderr,
            "nts: read a boolean from a promise holding something else\n");
    abort();
  }
  return nts_value_boolean(promise->value);
}

void nts_promise_fulfill_pointer(NtsPromise *promise, void *pointer) {
  nts_promise_require_owner("nts_promise_fulfill_pointer");
  if (promise->state != NTS_PROMISE_PENDING) {
    return;
  }
  NtsValue value = nts_value_of_handle(pointer, NTS_TAG_UNDEFINED);
  promise->native = true;
  nts_promise_fulfill(promise, value);
}

void *nts_promise_pointer(const NtsPromise *promise) {
  if (promise->state != NTS_PROMISE_FULFILLED || !promise->native) {
    fprintf(stderr,
            "nts: read a C handle from a promise holding something else\n");
    abort();
  }
  return nts_value_native(nts_value_load(&promise->value));
}

/* A null pointer for `undefined` and `null`, which is how a slot of a type
 * with one absence holds it: a `Promise<void>` among strings, raced. */
NtsHeader *nts_promise_reference(const NtsPromise *promise) {
  if (promise->state == NTS_PROMISE_FULFILLED &&
      NTS_TAG_IS_MANAGED(promise->value.tag)) {
    return nts_value_reference(nts_value_load(&promise->value));
  }
  uint32_t tag = nts_value_tag(promise->value);
  if (promise->state != NTS_PROMISE_FULFILLED || promise->native ||
      (tag != NTS_TAG_UNDEFINED && tag != NTS_TAG_NULL)) {
    fprintf(stderr,
            "nts: read a reference from a promise holding something else\n");
    abort();
  }
  return NULL;
}

/* What it holds, by its tag. A reference's null is told apart by the tag its
 * fulfilment gave it, where the fulfilment could say. */
static NtsValue nts_promise_said(const NtsPromise *promise) {
  NtsValue value = nts_value_load(&promise->value);
  if (NTS_TAG_IS_MANAGED(value.tag) && value.payload == 0) {
    fprintf(stderr, NTS_REFUSED
            "a promise's absent value read where nothing says whether it is "
            "`null` or `undefined`\n");
    abort();
  }
  return value;
}

/* No assertion about *how* it was settled, only that it was.
 *
 * The typed readers above assert because the compiler claimed to know which
 * kind it was and a mismatch is a compiler bug. This one is called exactly
 * when the compiler does not know, so there is nothing to check beyond the
 * tag being present -- and every fulfilment writes one. */
NtsValue nts_promise_value(const NtsPromise *promise) {
  if (promise->state != NTS_PROMISE_FULFILLED) {
    fprintf(stderr,
            "nts: read an erased value from a promise that is not fulfilled\n");
    abort();
  }
  /* An assertion, not a policy: lowering never reads a handle-carrying
   * promise through the erased reader, and if it ever did, `undefined` in
   * the handle's place would be a wrong answer rather than a refusal. */
  if (promise->native) {
    fprintf(stderr, "nts: read a C handle from a promise as a value\n");
    abort();
  }
  return nts_promise_said(promise);
}

/* Whether an `await` has to propagate a rejection instead of reading a value.
 *
 * The resumed state machine asks this before it reads the payload, because a
 * rejected promise has no payload to read -- both readers assert, so an
 * `await` of a rejected promise aborted the program until this existed. */
bool nts_promise_is_rejected(const NtsPromise *promise) {
  return promise->state == NTS_PROMISE_REJECTED;
}

/* Keep the complete tagged reason, including non-reference values. */
void nts_promise_reject_value(NtsPromise *promise, NtsValue reason) {
  nts_promise_require_owner("nts_promise_reject_value");
  if (promise->state != NTS_PROMISE_PENDING) {
    return;
  }
  nts_promise_validate_value(reason);
  nts_promise_reject_store(promise, reason);
}

NtsValue nts_promise_reason(const NtsPromise *promise) {
  if (promise->state != NTS_PROMISE_REJECTED) {
    fprintf(stderr,
            "nts: read a rejection reason from a promise that has none\n");
    abort();
  }
  return nts_value_load(&promise->value);
}

void nts_promise_reject_with(NtsPromise *result, const NtsPromise *source) {
  if (source->state != NTS_PROMISE_REJECTED) {
    fprintf(stderr,
            "nts: forwarded a rejection from a promise that has none\n");
    abort();
  }
  nts_promise_reject_value(result, nts_value_load(&source->value));
}

/* --- Combinators: `Promise.all` and `Promise.race` --------------------------
 *
 * Both are the same machine with two dials: how many settlements it waits for,
 * and whether it keeps the values. `all` waits for every fulfilment and fills
 * an array; `race` takes the first settlement of either kind and forwards it.
 * Writing them as one is not a saving -- it is the claim that they *are* one,
 * which is what the specification says: each subscribes to every element, in
 * order, before returning, and the result promise settles once.
 *
 * The combinator holds no type. `all`'s result array is allocated by the
 * compiler and handed in, because whether a payload is a double or a pointer
 * is a fact about the type and the compiler is the only party that has it --
 * and an array already carries its descriptor, so passing one says it once.
 */

typedef struct NtsCombinator {
  NtsHeader header;
  NtsPromise *result;
  /* The array being filled, or null for `race`, which keeps no values. */
  NtsArray *values;
  /* Fulfilments still owed. A rejection does not decrement it: `all` rejects
   * outright, and a count that could still reach zero afterwards would
   * fulfil a promise that is already rejected. The second settle would be
   * ignored, so this is belt and braces -- but the invariant worth having is
   * that zero *means* every element fulfilled. */
  uint32_t remaining;
} NtsCombinator;

/* One element's share: which combinator, which promise, and which slot of the
 * result it fills. A separate object per element rather than an index baked
 * into a closure, because a reaction's state is one managed reference and the
 * collector reaches the combinator through it. */
typedef struct NtsCombinatorSlot {
  NtsHeader header;
  NtsCombinator *combinator;
  NtsPromise *source;
  uint32_t index;
} NtsCombinatorSlot;

static const uint32_t nts_combinator_offsets[] = {
    (uint32_t)offsetof(NtsCombinator, result),
    (uint32_t)offsetof(NtsCombinator, values),
};

/* Cyclic: a slot points at the combinator, the combinator's result promise
 * holds reactions, and a reaction's state is a slot. */
static const NtsDescriptor nts_desc_combinator = {
    .kind = NTS_KIND_OBJECT,
    .size = (uint32_t)sizeof(NtsCombinator),
    .references = 2u,
    .cyclic = 1u,
    .offsets = nts_combinator_offsets,
    .name = "Combinator",
    .element = NTS_ARRAY_UNKNOWN,
};

static const uint32_t nts_combinator_slot_offsets[] = {
    (uint32_t)offsetof(NtsCombinatorSlot, combinator),
    (uint32_t)offsetof(NtsCombinatorSlot, source),
};

static const NtsDescriptor nts_desc_combinator_slot = {
    .kind = NTS_KIND_OBJECT,
    .size = (uint32_t)sizeof(NtsCombinatorSlot),
    .references = 2u,
    .cyclic = 1u,
    .offsets = nts_combinator_slot_offsets,
    .name = "CombinatorSlot",
    .element = NTS_ARRAY_UNKNOWN,
};

/* Copy a settled promise's payload onto another promise. `race` is exactly
 * this, and `all`'s rejection is the same thing for the rejected case. */
static void nts_promise_forward(NtsPromise *to, const NtsPromise *from) {
  if (from->state == NTS_PROMISE_REJECTED) {
    nts_promise_reject_value(to, nts_value_load(&from->value));
    return;
  }
  /* One arm, because there is one payload. `undefined` needs no case of its
   * own -- it is a tag like any other -- which is what the old `default:`
   * quietly stood in for, and what made an erased payload fulfil with
   * `undefined` when its arm was missing. */
  if (from->native) {
    nts_promise_fulfill_pointer(to,
                                nts_value_native(nts_value_load(&from->value)));
    return;
  }
  nts_promise_fulfill_value(to, nts_value_load(&from->value));
}

/* One element settled. */
static void nts_combinator_settled(void *state) {
  NtsCombinatorSlot *slot = (NtsCombinatorSlot *)state;
  NtsCombinator *all = slot->combinator;

  if (!all->values) {
    /* `race`: the first settlement of either kind wins, and a later one meets
     * an already-settled promise, which ignores it. */
    nts_promise_forward(all->result, slot->source);
  } else if (slot->source->state == NTS_PROMISE_REJECTED) {
    nts_promise_reject_value(all->result, nts_value_load(&slot->source->value));
  } else {
    /* An assertion: lowering refuses `Promise.all` over promises of C
     * handles (`combinator` in `hir/lower.rs` asks, rather than relying on
     * `Array<NativePointer>` being unrepresentable). */
    if (slot->source->native) {
      fprintf(stderr, "nts: a C handle settled a promise in `Promise.all`\n");
      abort();
    }
    /* By the element kind the array was laid out with. `references` alone
     * answered "a pointer, else a double", and an erased array holds 16-byte
     * tagged values while a boolean one holds a byte a slot: the first read
     * every result back as `undefined`, the second wrote eight bytes into each
     * one-byte slot and corrupted the heap past the array's end. A kind not
     * listed is refused rather than guessed at, as the descriptor asks. */
    NtsArray *values = all->values;
    NtsValue settled = nts_value_load(&slot->source->value);
    const NtsDescriptor *laid = values->header.descriptor;
    if (laid->element == NTS_ARRAY_VALUE) {
      settled = nts_promise_said(slot->source);
      nts_value_retain(settled);
      NTS_ITEMS(values, NtsValue)[slot->index] = settled;
    } else if (laid->element == NTS_ARRAY_REFERENCE) {
      NtsHeader *value = nts_value_reference(settled);
      nts_retain(value);
      NTS_ITEMS(values, NtsHeader *)[slot->index] = value;
    } else if (laid->element == NTS_ARRAY_BOOL) {
      NTS_ITEMS(values, bool)[slot->index] = nts_value_boolean(settled);
    } else if (laid->element == NTS_ARRAY_FLOAT &&
               laid->size == sizeof(double)) {
      NTS_ITEMS(values, double)[slot->index] = nts_value_number(settled);
    } else {
      fprintf(stderr,
              "nts: `Promise.all` given a result array of element kind %u, "
              "which it cannot store into\n",
              laid->element);
      abort();
    }
    if (--all->remaining == 0) {
      nts_promise_fulfill_reference(all->result, (NtsHeader *)all->values);
    }
  }

  /* The queue's reference, given back by running. */
  nts_release((NtsHeader *)slot);
}

static void nts_combinator_drop(void *state) {
  nts_release((NtsHeader *)state);
}

/* Subscribe to every element, in order, before returning.
 *
 * Eagerly and synchronously: the specification iterates the argument inside
 * the call, and a program can tell -- an element that settles between the call
 * and a later subscription would be missed by a lazy one. */
static NtsPromise *nts_combinator_new(NtsArray *promises, NtsArray *values) {
  nts_promise_require_owner("a promise combinator");

  NtsCombinator *all = (NtsCombinator *)nts_object_new(&nts_desc_combinator);
  all->result = nts_promise_new();
  all->values = values;
  /* Its own reference, because the caller keeps one. The compiler passes both
   * arrays as arguments and releases them after the call -- they are borrowed,
   * like every other argument -- while this field is listed in the descriptor
   * and released when the combinator dies. Storing without retaining made that
   * a reference nobody had taken, and the array was freed three times: once by
   * the caller's release, once by the combinator's, and once by the result
   * promise, which retains it at fulfilment.
   *
   * It read as a `Promise.all` that answered wrongly, and only when something
   * else disturbed the allocator: freed memory that no one has reused still
   * holds the right numbers. */
  nts_retain((NtsHeader *)values);
  all->remaining = promises->header.length;

  /* `Promise.all([])` is fulfilled by the time it is returned, with an empty
   * array. `Promise.race([])` is pending forever, which is not a special case
   * here so much as the absence of one: nothing was subscribed, so nothing
   * will ever settle it. */
  if (values && promises->header.length == 0) {
    nts_promise_fulfill_reference(all->result, (NtsHeader *)values);
  }

  for (uint32_t i = 0; i < promises->header.length; i++) {
    NtsPromise *source = NTS_ITEMS(promises, NtsPromise *)[i];
    NtsCombinatorSlot *slot =
        (NtsCombinatorSlot *)nts_object_new(&nts_desc_combinator_slot);
    slot->combinator = all;
    nts_retain((NtsHeader *)all);
    slot->source = source;
    nts_retain((NtsHeader *)source);
    slot->index = i;
    nts_promise_subscribe(
        source, (NtsTask){nts_combinator_settled, nts_combinator_drop, slot});
  }

  NtsPromise *result = all->result;
  nts_retain((NtsHeader *)result);
  nts_release((NtsHeader *)all);
  return result;
}

typedef struct NtsAllState NtsAllState;

/* Each reaction names a slot in the same allocation. The slot's backlink
 * borrows the owner, and the reaction holds the owner's counted reference. */
typedef struct NtsAllSlot {
  NtsAllState *owner;
  NtsPromise *source;
} NtsAllSlot;

struct NtsAllState {
  NtsHeader header;
  NtsPromise *result;
  NtsArray *values;
  uint32_t remaining;
  NtsAllSlot slots[];
};

static void nts_all_release_fields(NtsHeader *object) {
  NtsAllState *all = (NtsAllState *)object;
  nts_release((NtsHeader *)all->result);
  nts_release((NtsHeader *)all->values);
  for (uint32_t i = 0; i < object->length; i++) {
    nts_release((NtsHeader *)all->slots[i].source);
  }
}

static void nts_all_trace_fields(NtsHeader *object,
                                 void (*visit)(NtsHeader *)) {
  NtsAllState *all = (NtsAllState *)object;
  visit((NtsHeader *)all->result);
  visit((NtsHeader *)all->values);
  for (uint32_t i = 0; i < object->length; i++) {
    if (all->slots[i].source) {
      visit((NtsHeader *)all->slots[i].source);
    }
  }
}

static const NtsDescriptor nts_desc_all = {
    .kind = NTS_KIND_OBJECT,
    .size = (uint32_t)sizeof(NtsAllState),
    .cyclic = 1u,
    .name = "Promise.all state",
    .release_fields = nts_all_release_fields,
    .trace_fields = nts_all_trace_fields,
};

static void nts_all_reaction_release_fields(NtsHeader *object) {
  NtsReaction *reaction = (NtsReaction *)object;
  NtsAllSlot *slot = (NtsAllSlot *)reaction->state;
  if (slot) {
    nts_release((NtsHeader *)slot->owner);
  }
  nts_release((NtsHeader *)reaction->next);
}

static void nts_all_reaction_trace_fields(NtsHeader *object,
                                          void (*visit)(NtsHeader *)) {
  NtsReaction *reaction = (NtsReaction *)object;
  const NtsAllSlot *slot = (const NtsAllSlot *)reaction->state;
  if (slot) {
    visit((NtsHeader *)slot->owner);
  }
  if (reaction->next) {
    visit((NtsHeader *)reaction->next);
  }
}

/* A pending reaction stores the slot address until settlement transfers it
 * to the queue. The collector follows that address to the counted owner. */
static const NtsDescriptor nts_desc_all_reaction = {
    .kind = NTS_KIND_OBJECT,
    .size = (uint32_t)sizeof(NtsReaction),
    .cyclic = 1u,
    .name = "Promise.all reaction",
    .release_fields = nts_all_reaction_release_fields,
    .trace_fields = nts_all_reaction_trace_fields,
};

/* Store a fulfilled element at its input position, using the result's
 * element descriptor. Erased arrays hold whole tagged values. */
static void nts_all_store(NtsArray *values, uint32_t index,
                          const NtsPromise *source) {
  if (source->native) {
    /* The lowerer rules out handle payloads, which have no array slots. */
    fprintf(stderr, "nts: a C handle settled a promise in `Promise.all`\n");
    abort();
  }
  NtsValue settled = nts_value_load(&source->value);
  const NtsDescriptor *laid = values->header.descriptor;
  if (laid->element == NTS_ARRAY_VALUE) {
    settled = nts_promise_said(source);
    nts_value_retain(settled);
    NTS_ITEMS(values, NtsValue)[index] = settled;
  } else if (laid->element == NTS_ARRAY_REFERENCE) {
    NtsHeader *value = nts_value_reference(settled);
    nts_retain(value);
    NTS_ITEMS(values, NtsHeader *)[index] = value;
  } else if (laid->element == NTS_ARRAY_BOOL) {
    NTS_ITEMS(values, bool)[index] = nts_value_boolean(settled);
  } else if (laid->element == NTS_ARRAY_FLOAT && laid->size == sizeof(double)) {
    NTS_ITEMS(values, double)[index] = nts_value_number(settled);
  } else {
    fprintf(stderr,
            "nts: `Promise.all` given a result array of element kind %u, "
            "which it cannot store into\n",
            laid->element);
    abort();
  }
}

static void nts_all_settled(void *state) {
  NtsAllSlot *slot = (NtsAllSlot *)state;
  NtsAllState *all = slot->owner;
  NtsPromise *source = slot->source;
  /* Take the slot's reference. An outstanding source keeps only its own
   * promise alive once earlier jobs have run. */
  slot->source = 0;
  if (source->state == NTS_PROMISE_REJECTED) {
    nts_promise_reject_value(all->result, nts_value_load(&source->value));
  } else {
    nts_all_store(all->values, (uint32_t)(slot - all->slots), source);
    if (--all->remaining == 0) {
      nts_promise_fulfill_reference(all->result, (NtsHeader *)all->values);
    }
  }
  nts_release((NtsHeader *)source);
  nts_release((NtsHeader *)all);
}

static void nts_all_drop(void *state) {
  nts_release((NtsHeader *)((NtsAllSlot *)state)->owner);
}

static void nts_all_subscribe(NtsAllSlot *slot) {
  NtsPromise *source = slot->source;
  nts_retain((NtsHeader *)slot->owner);
  source->handled = true;
  if (source->state != NTS_PROMISE_PENDING) {
    nts_enqueue_microtask((NtsTask){nts_all_settled, nts_all_drop, slot});
    return;
  }
  NtsReaction *entry = (NtsReaction *)nts_object_new(&nts_desc_all_reaction);
  entry->run = nts_all_settled;
  entry->drop = nts_all_drop;
  entry->state = (NtsHeader *)slot;
  entry->next = source->reactions;
  source->reactions = entry;
}

NtsPromise *nts_promise_all(NtsArray *promises, NtsArray *values) {
  nts_promise_require_owner("Promise.all");
  uint32_t length = promises->header.length;
  if (values->header.length != length) {
    fprintf(stderr,
            "nts: `Promise.all` given a result array of the wrong size\n");
    abort();
  }
  NtsPromise *result = nts_promise_new();
  if (length == 0) {
    nts_promise_fulfill_reference(result, (NtsHeader *)values);
    return result;
  }

  if ((uint64_t)length * sizeof(NtsAllSlot) > SIZE_MAX - sizeof(NtsAllState)) {
    fprintf(stderr, "nts: `Promise.all` state is too large\n");
    abort();
  }
  size_t bytes = sizeof(NtsAllState) + (size_t)length * sizeof(NtsAllSlot);
  NtsAllState *all = (NtsAllState *)nts_alloc(bytes);
  all->header = (NtsHeader){
      .descriptor = &nts_desc_all,
      .reserved = nts_fresh_count(),
      .length = length,
  };
  nts_note_allocation();
  all->result = result;
  all->values = values;
  all->remaining = length;
  nts_retain((NtsHeader *)result);
  nts_retain((NtsHeader *)values);

  /* Fill the traced fields, then subscribe in input order. Subscribing is
   * synchronous even when a source has already settled. */
  for (uint32_t i = 0; i < length; i++) {
    NtsPromise *source = NTS_ITEMS(promises, NtsPromise *)[i];
    nts_retain((NtsHeader *)source);
    all->slots[i] = (NtsAllSlot){.owner = all, .source = source};
  }
  for (uint32_t i = 0; i < length; i++) {
    nts_all_subscribe(&all->slots[i]);
  }
  nts_release((NtsHeader *)all);
  return result;
}

NtsPromise *nts_promise_race(NtsArray *promises) {
  return nts_combinator_new(promises, 0);
}

/* --- Adoption: a promise settled with another promise ----------------------
 *
 * `async function f() { return g(); }`. The outer promise does not take the
 * inner *promise* as its value; it takes the inner's eventual settlement, and
 * it takes it two microtasks later. Both halves are observable, which is why
 * this is a runtime operation rather than a copy at the settle site.
 *
 * **Two hops, and the specification says which two.** Resolving a promise with
 * a thenable enqueues `NewPromiseResolveThenableJob`, which is the first; that
 * job subscribes, and the subscription's reaction is the second. So a `return
 * g()` whose `g()` has already settled still resolves one tick after a `return
 * await g()` would -- measured against node before this was written, with a
 * chain of eight microtasks to count against:
 *
 *     tick0 tick1 AWAIT tick2 ADOPT tick3 ...
 *
 * Collapsing the two into one subscription would resolve a tick early, which is
 * the same mistake `nts_promise_subscribe` documents itself against for an
 * already-settled promise. */
typedef struct NtsAdoption {
  NtsHeader header;
  NtsPromise *outer;
  NtsPromise *inner;
} NtsAdoption;

static const uint32_t nts_adoption_offsets[] = {
    (uint32_t)offsetof(NtsAdoption, outer),
    (uint32_t)offsetof(NtsAdoption, inner),
};

static const NtsDescriptor nts_desc_adoption = {
    .kind = NTS_KIND_OBJECT,
    .size = (uint32_t)sizeof(NtsAdoption),
    .references = 2u,
    .cyclic = 1u,
    .offsets = nts_adoption_offsets,
    .name = "Adoption",
    .element = NTS_ARRAY_UNKNOWN,
};

static void nts_adoption_drop(void *state) { nts_release((NtsHeader *)state); }

/* The inner settled: copy it across. `nts_promise_forward` is the same payload
 * copy `race` makes, and for the same reason -- there is one payload and the
 * rejected arm is the only one that needs telling apart. */
static void nts_adoption_settled(void *state) {
  NtsAdoption *adoption = (NtsAdoption *)state;
  nts_promise_forward(adoption->outer, adoption->inner);
  /* The reaction's reference, given back by running. */
  nts_release((NtsHeader *)adoption);
}

/* The first hop. Subscribing here rather than in `nts_promise_adopt` is the
 * whole of the tick this costs, and the reference the queue held passes
 * straight to the subscription. The adoption holds the inner promise, so that
 * move can close a cycle, as a frame's does. */
static void nts_adoption_begin(void *state) {
  NtsAdoption *adoption = (NtsAdoption *)state;
  nts_promise_suspend(adoption->inner, (NtsTask){nts_adoption_settled,
                                                 nts_adoption_drop, adoption});
}

void nts_promise_adopt(NtsPromise *outer, NtsPromise *inner) {
  nts_promise_require_owner("nts_promise_adopt");
  NtsAdoption *adoption = (NtsAdoption *)nts_object_new(&nts_desc_adoption);
  adoption->outer = outer;
  nts_retain((NtsHeader *)outer);
  adoption->inner = inner;
  nts_retain((NtsHeader *)inner);
  nts_enqueue_microtask(
      (NtsTask){nts_adoption_begin, nts_adoption_drop, adoption});
}

uint32_t nts_promise_pair(const NtsPromise *promise) {
  return promise->resolutions;
}

void nts_promise_resolve_value(NtsPromise *promise, NtsValue value) {
  nts_promise_require_owner("nts_promise_resolve_value");
  if (nts_is_promise(value)) {
    nts_promise_adopt(promise, (NtsPromise *)nts_value_reference(value));
    return;
  }
  nts_promise_fulfill_value(promise, value);
}

bool nts_promise_claim(NtsPromise *promise, uint32_t pair) {
  nts_promise_require_owner("nts_promise_claim");
  if (promise->resolutions != pair) {
    return false;
  }
  /* Each use is at least one microtask of thenable after thenable resolving
   * one promise, so this is out of reach of any program that finishes -- and
   * wrapping would make the executor's pair live again, which is a wrong
   * answer where stopping is only a refusal. */
  if (pair == UINT32_MAX) {
    fprintf(stderr, "nts: a promise resolved through more than %u thenables\n",
            (unsigned)UINT32_MAX);
    abort();
  }
  promise->resolutions = pair + 1;
  return true;
}
