/* Collection. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* Give up what a dying object was holding.
 *
 * A field is a slot with an owner, so an object that is about to stop existing
 * has to release everything its slots hold -- otherwise a tree of objects leaks
 * everything below its root, which is the shape of leak that looks like it
 * works right up until it doesn't. */
static void nts_release_contents(NtsHeader *object) {
  const NtsDescriptor *descriptor = object->descriptor;
  if (descriptor->release_fields) {
    descriptor->release_fields(object);
  } else if (descriptor->references || descriptor->erased) {
    nts_each_reference(object, nts_release, NTS_EDGES_OWNED);
  }
}

static void nts_maybe_collect(void);

/* Clear a candidate only while its entry still names it. The collector calls
 * this before discarding an entry; ordinary death removes it immediately.
 * A holder's header belongs to its foreign family, with no prefix to read. */
static void nts_root_clear(NtsHeader *object) {
#ifdef NTS_PROVIDER_RC
  if (!nts_is_holder(object)) {
#if NTS_POISON
    size_t slot = nts_root_index(object);
    if ((object->flags & NTS_BUFFERED) == 0 || slot >= nts_env->roots_len ||
        nts_env->roots[slot] != object) {
      fprintf(stderr, "nts: a candidate has a stale roots index\n");
      abort();
    }
#endif
    nts_root_index_store(object, NTS_ROOT_NONE);
  }
#endif
  object->flags &= ~NTS_BUFFERED;
}

#ifdef NTS_PROVIDER_RC
static void nts_unbuffer_root(NtsHeader *object) {
  size_t slot = nts_root_index(object);
  if (slot >= nts_env->roots_len || nts_env->roots[slot] != object) {
    fprintf(stderr, "nts: removing a candidate with a stale roots index\n");
    abort();
  }
  nts_root_clear(object);
  size_t last = --nts_env->roots_len;
  if (slot != last) {
    NtsHeader *moved = nts_env->roots[last];
    nts_env->roots[slot] = moved;
    if (!nts_is_holder(moved)) {
      nts_root_index_store(moved, slot);
    }
  }
}
#endif

/* Objects whose count has reached zero and whose contents have not been given
 * up yet, linked through the count word -- which is free, because the count is
 * zero and the object is going away.
 *
 * Threading the list through the objects is what makes destruction iterative
 * rather than recursive, and that is not a micro-optimization: releasing the
 * head of a million-node list recursively is a million C stack frames. It also
 * means destruction allocates nothing and so cannot fail. */

/* Destroy an object whose count has reached zero: give up what it holds, then
 * give the memory back. */
static inline void nts_link_dying(NtsHeader *object) {
  /* Marked before the count word stops being one. Everything that reads a
   * count has to know not to, and the flags word is the only part of the
   * header still saying what this is. */
  object->flags |= NTS_DYING;
  object->reserved = (uintptr_t)nts_env->dying;
  nts_env->dying = object;
}

static void nts_destroy(NtsHeader *object) {
  nts_link_dying(object);
  if (nts_env->draining) {
    /* An outer call owns the list and will get to it. */
    return;
  }

  nts_env->draining = true;
  while (nts_env->dying) {
    NtsHeader *dead = nts_env->dying;
    nts_env->dying = (NtsHeader *)dead->reserved;
#ifdef NTS_PROVIDER_RC
    /* Bacon/Rajan, ECOOP 2001, Fig. 2 (Release/MarkRoots): Free is deferred
     * while Roots still names the node. Remove that entry first, and ordinary
     * synchronous destruction can free its storage now. Never mutate a roots
     * vector the collector is currently walking; its existing deferred path
     * handles those deaths. https://doi.org/10.1007/3-540-45337-7_12 */
    if ((dead->flags & NTS_BUFFERED) && !nts_env->collecting &&
        !nts_is_holder(dead)) {
      nts_unbuffer_root(dead);
    }
#endif
    /* This may link more objects into the list, which the loop picks up. */
    nts_release_contents(dead);
    if (dead->flags & NTS_BUFFERED) {
      /* An emptied shell (see `nts_release`): the candidate buffer still
       * names it, so only its contents go now, and the collector frees its
       * memory when it empties the buffer (`nts_collect_pass`). Its contents
       * are the foreign ones too -- the handles in its erased slots, a GTK
       * button among them, and its foreign fields -- which `nts_free` would
       * otherwise give back only when the collector frees the shell; each
       * slot is cleared as it goes, so that free finds nothing left to give
       * back twice. The count word is a count again, zero; `NTS_DYING` stays,
       * and with `NTS_BUFFERED` beside it that pair is the shell's mark --
       * nothing else ever carries both. */
      nts_give_up_foreign(dead);
      dead->reserved = 0;
      continue;
    }
    nts_env->reclaimed++;
    nts_free(dead);
  }
  nts_env->draining = false;
  /* Candidate additions during the drain could not collect: their count
   * words were links. Revisit admission once every death is settled. */
  nts_maybe_collect();
}

/* --- The cycle collector ---------------------------------------------------
 *
 * Reference counting reclaims everything the moment it becomes garbage, except
 * a cycle: every object in one is held by another object in the same one, so no
 * count reaches zero and the last release never happens. It takes one line of
 * TypeScript to build (`this.next = this`), so this is not a hypothetical.
 *
 * Trial deletion, after Bacon and Rajan. A release that does *not* reach zero
 * might have removed the last reference from outside a cycle, so the object
 * becomes a candidate. Collection then asks, of the subgraph reachable from the
 * candidates: if every reference that comes from inside this subgraph were
 * removed, would anything still be referenced? Whatever would not is garbage,
 * and the counts are put back for whatever would.
 *
 * Two things keep this off programs that do not need it. A type that cannot
 * lead back to itself can never be in a cycle, and the compiler works out which
 * those are, so most releases never buffer anything at all. And an object whose
 * count reaches zero is reclaimed by counting as before -- the collector only
 * ever sees what counting could not.
 *
 * The traversals are iterative. The recursive form is what the paper gives and
 * what is easiest to read, but its depth is the depth of the object graph, and
 * a long list reachable from one candidate would be a C stack frame per link.
 */

/* Candidate roots, and the shared worklist the traversals run on. */

/* Collection runs when this many candidates have accumulated. Any threshold is
 * a guess; what it trades is promptness against how often the walk happens, and
 * a program that wants to decide for itself calls `nts_collect_cycles`. */
/* PHP's `GC_ROOT_BUFFER_MAX_ENTRIES`, which implements the same paper. It is a
 * bound for a program that makes cycles faster than it reaches a checkpoint;
 * the checkpoint pass is what actually keeps a normal program flat.
 *
 * A generational scheme -- a small nursery, mature roots aged separately -- is
 * the usual next step, and the measurement does not support building one here.
 * 20,000 checkpoint collections cost 2ms with no live cycles kept and 3ms with
 * five thousand, so the pass is already flat in the size of the live set: a
 * candidate found live is taken out of the buffer and is not looked at again
 * unless something decrements it. Generations pay for themselves where mature
 * candidates *accumulate*, and here they do not. */
#define NTS_COLLECT_THRESHOLD 10000u

/* Fixed between collections: at least 10,000 candidates, or the allocations
 * still live after the last pass. Survivors make tracing a large live graph
 * amortised rather than repeated at every small batch (json-stringify-doc).
 *
 * Do not derive this bound from the live count while garbage accumulates.
 * That count includes a dead buffered array AND its backing allocation, but
 * Roots has only its header. live_count/2 can grow just ahead of every newly
 * added candidate forever; 317 parses reached 1,268,638 roots with epoch 0.
 * A bound fixed by the last pass cannot be raised by the garbage it must find.
 * Recheck after destruction too: a drain can defer admission while count words
 * hold dying-list links. The public release fast path remains unchanged. */
static size_t nts_collect_threshold(void) {
  size_t at = nts_env->collect_at;
  return at > NTS_COLLECT_THRESHOLD ? at : NTS_COLLECT_THRESHOLD;
}

static void nts_maybe_collect(void) {
  if (!nts_env->draining && !nts_env->collecting &&
      nts_env->roots_len >= nts_collect_threshold()) {
    nts_collect_cycles();
  }
}

static void nts_push(NtsHeader ***buffer, size_t *len, size_t *cap,
                     NtsHeader *object) {
  if (*len == *cap) {
    size_t grown = *cap ? *cap * 2u : 64u;
    NtsHeader **moved =
        (NtsHeader **)nts_heap_resize(*buffer, grown * sizeof(NtsHeader *), 0);
    if (!moved) {
      fprintf(stderr, "nts: out of memory collecting cycles\n");
      abort();
    }
    *buffer = moved;
    *cap = grown;
  }
  (*buffer)[(*len)++] = object;
}

/* A full root buffer grows and appends together on the slow path. */
static NTS_NOINLINE void nts_push_growing_root(NtsHeader *object) {
  nts_push(&nts_env->roots, &nts_env->roots_len, &nts_env->roots_cap, object);
}

static void nts_work_push(NtsHeader *object) {
  nts_push(&nts_env->work, &nts_env->work_len, &nts_env->work_cap, object);
}

static uint32_t nts_color(const NtsHeader *object) {
  return object->flags & NTS_COLOR_MASK;
}

static void nts_paint(NtsHeader *object, uint32_t color) {
  object->flags = (object->flags & ~NTS_COLOR_MASK) | color;
}

/* The producers -- decrements, a suspended state's move into a reaction and
 * fallen foreign holders -- share the metadata contract. A holder has no heap
 * prefix; its family keeps its header valid until collector processing and its
 * old deferred lifetime is retained. */
static void nts_buffer_root(NtsHeader *object) {
  if (object->flags & NTS_BUFFERED) {
    return;
  }
  object->flags |= NTS_BUFFERED;
#ifdef NTS_PROVIDER_RC
#if NTS_POISON
  if (!nts_is_holder(object) && nts_root_index(object) != NTS_ROOT_NONE) {
    fprintf(stderr, "nts: buffering an allocation with a stale roots index\n");
    abort();
  }
#endif
  if (!nts_is_holder(object)) {
    nts_root_index_store(object, nts_env->roots_len);
  }
#endif
  if (nts_env->roots_len == nts_env->roots_cap) {
    nts_push_growing_root(object);
  } else {
    nts_env->roots[nts_env->roots_len++] = object;
  }
  nts_env->candidates++;
}

/* A non-zero decrement may have cut the last reference from outside a cycle.
 * Conservative cyclic descriptors stay conservative. */
static void nts_possible_root(NtsHeader *object) {
  if (!object->descriptor->cyclic || nts_color(object) == NTS_PURPLE) {
    return;
  }
  nts_paint(object, NTS_PURPLE);
  nts_buffer_root(object);
}

/* The whole release of a counted object -- not null, not immortal -- out of
 * line. `nts_release` calls it for everything it does not decide inline: a
 * count reaching zero, an object already dying, and a release of a type that
 * can lead back to itself whose object is not yet a cycle candidate, which may
 * buffer it and start a collection. A rare release inside a function that is
 * itself inlined everywhere calls it directly, so the fast path is not copied
 * there for nothing (`nts_str_append`'s growth). */
static NTS_NOINLINE void nts_release_counted(NtsHeader *object);

#if defined(NTS_CLOSED_PAIRS) && defined(NTS_PROVIDER_RC)
/* What the class's generated test finds: the peer of a closed pair with both
 * edges already cleared, the object itself for a self edge, or null. */
static inline NtsHeader *nts_closed_peer(NtsHeader *object) {
  /* Trial counts cannot establish ownership, and the roots vector may be
   * under a collector walk. A running destruction drain is fine. */
  if (nts_env->collecting) {
    return NULL;
  }
  const NtsDescriptor *descriptor = object->descriptor;
  NtsClosedPairProbe probe =
      descriptor->flags & NTS_DESC_PRIMITIVE
          ? ((const NtsPrimitiveClosedPairDescriptor *)descriptor)->probe
          : ((const NtsClosedPairDescriptor *)descriptor)->probe;
  return probe(object);
}

/* The release that leaves one count on an object whose class has a test. */
static NTS_NOINLINE void nts_release_to_one(NtsHeader *object) {
  object->reserved = 1;
  NtsHeader *peer = nts_closed_peer(object);
  if (!peer) {
    /* A candidate, exactly as without a test. */
    if (object->flags & NTS_BUFFERED) {
      nts_paint(object, NTS_PURPLE);
      return;
    }
    nts_possible_root(object);
    nts_maybe_collect();
    return;
  }
  /* Both incoming counts were consumed by the cleared edges. Remove both
   * roots and mark both dying before any remaining field is released. */
  if (object->flags & NTS_BUFFERED) {
    nts_unbuffer_root(object);
  }
  if (peer != object) {
    if (peer->flags & NTS_BUFFERED) {
      nts_unbuffer_root(peer);
    }
    nts_link_dying(peer);
  }
#ifdef NTS_COUNT_OPERATIONS
  nts_env->pair_deaths += peer == object ? 1u : 2u;
#endif
#ifdef NTS_MEMORY_CENSUS
  census_note_pair_deaths(peer == object ? 1u : 2u);
#endif
  nts_destroy(object);
}
#endif

void nts_release(NtsHeader *object) {
#ifdef NTS_COUNT_OPERATIONS
  nts_env->releases++;
#endif
  if (!object) {
    return;
  }
  const uintptr_t count = object->reserved;
  if (count == NTS_IMMORTAL) {
    return;
  }
  /* The common release: a reference given back while others remain. A dying
   * object is the rest's -- its count word is the dying list's link. */
  if (count > 1 && (object->flags & NTS_DYING) == 0) {
    /* Of a type no cycle can pass through: no candidate to buffer and no
     * collection to start. */
    if (!object->descriptor->cyclic) {
      object->reserved = count - 1;
      return;
    }
#if defined(NTS_CLOSED_PAIRS) && defined(NTS_PROVIDER_RC)
    if (count == 2 && object->descriptor->cyclic == NTS_CYCLIC_CLOSED_PAIR) {
      nts_release_to_one(object);
      return;
    }
#endif
    /* Of one a cycle can, already a candidate. All `nts_possible_root` does
     * for it is mark it purple again, and the buffer does not grow, so this
     * cannot be the release that reaches the collection threshold; one that
     * came due while a collection could not run waits for the next new
     * candidate or the next checkpoint. A linked list or a tree moved and
     * walked is released this way over and over -- each move retains (black)
     * and releases (purple) the same few objects -- and the call around it was
     * a quarter of `awfy-towers`: 49.2 -> 35.2 us, `awfy-list` 18.3 -> 12.1. */
    if ((object->flags & NTS_BUFFERED) != 0) {
      object->reserved = count - 1;
      object->flags = (object->flags & ~NTS_COLOR_MASK) | NTS_PURPLE;
      return;
    }
  }
  nts_release_counted(object);
}

static NTS_NOINLINE void nts_release_counted(NtsHeader *object) {
  /* Already dying, so its count word is the dying list's next pointer and
   * decrementing it would corrupt the list -- which is what freed
   * `Promise.all`'s values array out from under a live reader.
   *
   * This arrives constantly and is not an error. `nts_release_contents` on one
   * dying object walks a field pointing at another, and the collector puts
   * every zero-count black root through this same drain in one pass, so two
   * objects that die together will each release the other. Ignoring it is
   * *right* rather than merely safe: the object is being freed either way, and
   * the reference being given up is one the destroy already accounts for. */
  if ((object->flags & NTS_DYING) != 0) {
    return;
  }
  if (object->reserved > 1) {
    object->reserved--;
    /* A surviving non-cyclic decrement adds no candidate and must not poll
     * collection: an unrelated pending cycle can release foreign handles and
     * run program code. This also covers string retirement's direct call to
     * this slow path, matching nts_release's inline non-cyclic path.
     * Pending roots wait for a new cyclic candidate, a checkpoint or explicit
     * collection. They cannot grow without candidate releases or the moves
     * that offer one (`nts_promise_suspend`), and both poll. */
    if (object->descriptor->cyclic) {
      nts_possible_root(object);
      /* Not while destroying: the dying list keeps its next pointer in the
       * count word, so an object on it has no count for the collector to read.
       */
      nts_maybe_collect();
    }
    return;
  }

  object->reserved = 0;
  /* The string path handles its acyclic backing edge directly. */
  if (object->descriptor->kind == NTS_KIND_STRING) {
    nts_free_string(object);
    return;
  }
  nts_paint(object, NTS_BLACK);
  if (object->flags & NTS_BUFFERED) {
    /* Ordinary managed death removes the candidate entry before returning
     * storage (`nts_destroy`). During collector walks, removal must wait: an
     * emptied shell keeps the entry valid until the next pass. In either case
     * its contents go now -- a button in an `unknown[]` must be given back
     * when the array goes (`examples/interop/gtk-values` under counting).
     *
     * A holder has no heap prefix for an index, so keeps the old timing.
     * What it holds is its family's to give back, and the collector does that
     * when it reclaims the holder. */
    if (!nts_is_holder(object)) {
      nts_destroy(object);
    } else {
      nts_maybe_collect();
    }
    return;
  }
  nts_destroy(object);
}

void nts_release_inline_string(NtsHeader *string) {
#ifdef NTS_COUNT_OPERATIONS
  nts_env->releases++;
#endif
  if (!string) {
    return;
  }
#if NTS_POISON || !defined(__OPTIMIZE__)
  assert((string->flags & NTS_STRING_SLICE) == 0 &&
         nts_str_is_inline((const NtsString *)string));
#endif
  if (string->reserved == NTS_IMMORTAL || (string->flags & NTS_DYING) != 0) {
    return;
  }
  if (string->reserved > 1) {
    string->reserved--;
    return;
  }
  string->reserved = 0;
  nts_reclaim_string_block(string);
}

/* Remove, from the subgraph reachable from the candidates, every reference that
 * comes from inside it. What is left counted is referenced from outside. */
static void nts_mark_gray_child(NtsHeader *child) {
  if (child->reserved != NTS_IMMORTAL) {
    child->reserved--;
  }
  nts_work_push(child);
}

static void nts_mark_gray(NtsHeader *root) {
  nts_env->work_len = 0;
  nts_work_push(root);
  while (nts_env->work_len) {
    NtsHeader *object = nts_env->work[--nts_env->work_len];
    if (nts_color(object) == NTS_GRAY || object->reserved == NTS_IMMORTAL) {
      continue;
    }
    nts_paint(object, NTS_GRAY);
    nts_each_traced(object, nts_mark_gray_child);
  }
}

/* Put the counts back for everything that turned out to be referenced from
 * outside, and for everything reachable from it. */
static void nts_scan_black_child(NtsHeader *child) {
  if (child->reserved != NTS_IMMORTAL) {
    child->reserved++;
  }
  if (nts_color(child) != NTS_BLACK) {
    nts_paint(child, NTS_BLACK);
    nts_work_push(child);
  }
}

static void nts_scan_black(NtsHeader *root) {
  /* Runs inside `nts_scan`'s loop, so it uses the tail of the same worklist
   * rather than clearing it. */
  size_t floor = nts_env->work_len;
  nts_paint(root, NTS_BLACK);
  nts_work_push(root);
  while (nts_env->work_len > floor) {
    NtsHeader *object = nts_env->work[--nts_env->work_len];
    nts_each_traced(object, nts_scan_black_child);
  }
}

static void nts_scan_child(NtsHeader *child) { nts_work_push(child); }

static void nts_scan(NtsHeader *root) {
  nts_env->work_len = 0;
  nts_work_push(root);
  while (nts_env->work_len) {
    NtsHeader *object = nts_env->work[--nts_env->work_len];
    if (nts_color(object) != NTS_GRAY) {
      continue;
    }
    if (object->reserved > 0 && object->reserved != NTS_IMMORTAL) {
      /* Still referenced from outside the subgraph: alive, and so is
       * everything it can reach. */
      nts_scan_black(object);
      continue;
    }
    nts_paint(object, NTS_WHITE);
    nts_each_traced(object, nts_scan_child);
  }
}

/* Gather what is left white: referenced only from within the subgraph, which is
 * the definition of a garbage cycle.
 *
 * Gather, not free. Freeing during the walk is the obvious thing and it is
 * wrong: two objects in a cycle point at each other, so after the first is
 * freed the second still names it, and the walk reads a color out of memory
 * that is gone. The recursive form the paper gives frees *after* recursing,
 * which has the same effect; a worklist has to say so. */

/* Candidates that reached zero while the buffer held them. They are reclaimed
 * at the very end of a collection and never during one -- see the reclaim pass
 * in `nts_collect_cycles` for why the timing is the whole point. */

static void nts_collect_white_child(NtsHeader *child) { nts_work_push(child); }

static void nts_gather_white(NtsHeader *root) {
  nts_env->work_len = 0;
  nts_work_push(root);
  while (nts_env->work_len) {
    NtsHeader *object = nts_env->work[--nts_env->work_len];
    if (nts_color(object) != NTS_WHITE || (object->flags & NTS_BUFFERED)) {
      continue;
    }
    nts_paint(object, NTS_BLACK);
    nts_each_traced(object, nts_collect_white_child);
    nts_push(&nts_env->dead, &nts_env->dead_len, &nts_env->dead_cap, object);
  }
}

/* One collection pass: mark, scan, gather, free, then reclaim the candidates
 * that reached zero while buffered. Answers whether it freed anything. */
static bool nts_collect_pass(void) {
  nts_env->collecting = true;

  /* Mark. A candidate that is no longer purple was retained since it was
   * buffered, so it is reachable and not a root; one whose count reached zero
   * while buffered was left for exactly this moment. */
  size_t kept = 0;
  for (size_t index = 0; index < nts_env->roots_len; index++) {
    NtsHeader *root = nts_env->roots[index];
    if (nts_color(root) == NTS_PURPLE && root->reserved > 0 &&
        root->reserved != NTS_IMMORTAL) {
      nts_mark_gray(root);
      nts_env->roots[kept] = root;
#ifdef NTS_PROVIDER_RC
      if (kept != index && !nts_is_holder(root)) {
        nts_root_index_store(root, kept);
      }
#endif
      kept++;
      continue;
    }
    nts_root_clear(root);
    if (nts_color(root) == NTS_BLACK && root->reserved == 0 &&
        !nts_is_holder(root)) {
      /* Set aside, not destroyed. Destroying here runs real releases in the
       * middle of trial deletion, and a release that takes an already-gray
       * root to zero repaints it black -- after which `nts_scan` skips it for
       * not being gray, `nts_gather_white` skips it for not being white, and
       * emptying the buffer below drops the last pointer to it. One object per
       * collection, leaked in a way no count disagrees about: a linked list
       * built head-first leaked exactly one link at every length above two. */
      nts_push(&nts_env->zeroed, &nts_env->zeroed_len, &nts_env->zeroed_cap,
               root);
    }
  }
  nts_env->roots_len = kept;

  for (size_t index = 0; index < nts_env->roots_len; index++) {
    nts_scan(nts_env->roots[index]);
  }

  /* Collect. The buffered flag is cleared first for every root, because
   * `nts_collect_white` refuses to free anything still buffered -- which is
   * how a root that is white but still in the buffer stays reachable until
   * its own turn. */
  for (size_t index = 0; index < nts_env->roots_len; index++) {
    nts_root_clear(nts_env->roots[index]);
  }
  nts_env->dead_len = 0;
  for (size_t index = 0; index < nts_env->roots_len; index++) {
    nts_gather_white(nts_env->roots[index]);
  }
  nts_env->roots_len = 0;

  /* Every one of these is garbage and every reference between them has
   * already been accounted for, so this frees the memory and nothing else --
   * releasing contents here would decrement counts a second time.
   *
   * In three passes, because freeing is not silent. Giving up a foreign slot
   * can finalize a foreign object, and a finalizing GObject runs its
   * handlers' notifies, each of which releases a lent closure -- one of these,
   * possibly, not yet reached. So every one is marked dying first, which a
   * release ignores (see `nts_release`); then each garbage node is severed, its
   * object disconnecting the closures it held, whose notifies meet the same
   * mark; and only then is anything freed. */
  /* **Nothing foreign runs while `roots` is live.** A notify can release an
   * object to a non-zero count, which buffers it -- `nts_push` onto `roots`,
   * which may move the array under a walk still indexing it. The candidate
   * walks are all above, and `roots_len` is zero from here; a reorder that
   * moved severing up would corrupt quietly, so it is refused loudly. */
  if (nts_env->roots_len != 0) {
    fprintf(stderr, "nts: the collector reached foreign code with candidates "
                    "still being walked\n");
    abort();
  }
  bool freed = nts_env->dead_len > 0 || nts_env->zeroed_len > 0;
  for (size_t index = 0; index < nts_env->dead_len; index++) {
    if (!nts_is_holder(nts_env->dead[index])) {
      nts_env->dead[index]->flags |= NTS_DYING;
    }
  }
  for (size_t index = 0; index < nts_env->dead_len; index++) {
    NtsHeader *dead = nts_env->dead[index];
    if (nts_is_holder(dead)) {
      /* Out of the list before the family runs: severing may free the node,
       * and the pass below must not read it to learn that it was one. */
      nts_env->dead[index] = NULL;
      nts_holders[dead->length]->sever(dead);
    }
  }
  for (size_t index = 0; index < nts_env->dead_len; index++) {
    NtsHeader *dead = nts_env->dead[index];
    if (dead != NULL) {
      nts_env->reclaimed++;
      nts_free(dead);
    }
  }
  nts_env->dead_len = 0;

  /* Now, with every count settled and the buffer already empty, reclaim what
   * was found dead at the start. Nearly all of it is emptied shells: a
   * candidate gives its contents back the moment its count reaches zero
   * (`nts_release`), so only its memory was left, and that is freed here
   * without walking it -- releasing what it held a second time would take
   * counts below the truth. Anything else zeroed is destroyed as usual, and
   * nothing here can free memory the walks above still name: a zeroed root's
   * references were never trial-deleted, so every child of one keeps a count
   * it did not get from inside the subgraph and cannot have been painted
   * white.
   *
   * These cannot reach each other -- a zeroed object is one nothing points at
   * -- so no entry in this list is freed twice. */
  for (size_t index = 0; index < nts_env->zeroed_len; index++) {
    NtsHeader *zeroed = nts_env->zeroed[index];
    if (zeroed->flags & NTS_DYING) {
      nts_env->reclaimed++;
      nts_free(zeroed);
    } else {
      nts_destroy(zeroed);
    }
  }
  nts_env->zeroed_len = 0;
  nts_env->collecting = false;
  return freed;
}

/* **A collection leaves nothing it could collect.** A pass releases objects
 * after its walks -- severing a holder runs its family's releases, and the
 * reclaim destroys what was zeroed -- and one taken to zero while it is itself
 * buffered, a cycle candidate the program let go of earlier, becomes an emptied
 * shell that the buffer still names, left for the next pass by the design the
 * reclaim pass explains. So one pass could return with garbage still in the
 * buffer, and every caller that asks this question means "now":
 * the leak check after a run (a rejection reason with an `unknown` field,
 * passed through `.finally` then `.catch`, was counted held: it was the
 * reason, freed by the next collection), and a host's end-of-document check.
 *
 * Passes repeat while one freed something and left candidates behind. Each
 * repeat follows a pass that freed at least one object, so it ends. */
void nts_collect_cycles(void) {
  if (nts_env->collecting) {
    return;
  }
  /* Not inside a region's call: what a collection frees would be counted in
   * the region's window, and nothing the call made is a candidate anyway. One
   * that came due waits for the next candidate or the next checkpoint, as one
   * due during a collection does. */
  if (nts_env->region) {
    return;
  }
  while (nts_collect_pass() && nts_env->roots_len > 0) {
  }
  nts_env->collect_at = nts_env->allocated - nts_env->reclaimed;
  nts_env->epoch++;
}

size_t nts_cycle_candidates(void) { return nts_env->candidates; }

uint64_t nts_collection_epoch(void) { return nts_env->epoch; }
