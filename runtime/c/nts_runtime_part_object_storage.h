/* Object storage. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* Storage an object owns that does not live in its own block.
 *
 * There is exactly one kind today: an array that outgrew the elements sitting
 * inline after its header allocated a bigger block, and until this existed
 * nothing ever gave that block back. `nts_free` returned the *header*, whose
 * size is the header's alone, so the elements were not merely unfreed -- they
 * were unaccounted, and `nts_live_bytes` reported a program that had leaked
 * them as holding nothing. 200,000 arrays grown to 128 doubles and released
 * held 200MB resident afterwards, which is the whole of what they ever
 * allocated.
 *
 * Called from `nts_free` rather than from the two death paths, so that a third
 * one cannot be added without it. */
/* A table's block size, for its accounting: beside the table's code below. */
static size_t nts_map_block_bytes(uint32_t capacity, uint32_t slots,
                                  uint8_t layout);

static void nts_free_storage(NtsHeader *object) {
  /* A map owns three of them, and a Set two -- the same question the array
   * above answers, asked of the type that made the question worth asking. */
  if (object->descriptor->kind == NTS_KIND_MAP) {
    NtsMap *map = (NtsMap *)object;
    if (map->keys) {
      nts_env->bytes_held -=
          nts_map_block_bytes(map->capacity, map->slots, map->layout);
    }
    /* Paired with the `nts_note_allocation` in `nts_map_rehash`, the same way
     * the rehash pairs the one it replaces. A table that was never grown has no
     * block and none to give back. */
    if (map->keys) {
      nts_env->reclaimed++;
    }
    /* `keys` is the block: the other columns point into it. */
    nts_side_free(map->keys, "a table");
    map->keys = 0;
    map->values = 0;
    map->index = 0;
    map->hashes = 0;
    return;
  }
  /* The bytes an `ArrayBuffer` owns. A transferred buffer already gave them
   * back and says so by having none. */
  if (object->descriptor->kind == NTS_KIND_BUFFER) {
    NtsBuffer *buffer = (NtsBuffer *)object;
    if (buffer->bytes) {
      nts_env->bytes_held -= buffer->reserved_bytes;
      nts_env->reclaimed++;
      nts_side_free(buffer->bytes, "a buffer's bytes");
      buffer->bytes = 0;
    }
    return;
  }
  /* A boxed record, given back through its box's own function -- never NULL,
   * which `nts_boxed_new` refuses, and refused here too for a box made some
   * other way. */
  if (object->descriptor->kind == NTS_KIND_BOXED) {
    NtsBoxed *box = (NtsBoxed *)object;
    if (box->free == NULL) {
      fprintf(stderr, "nts: a boxed record with no function to free it\n");
      abort();
    }
    if (box->boxed) {
      box->free(box->boxed, box->data);
      box->boxed = 0;
    }
    return;
  }
  if (object->descriptor->kind != NTS_KIND_ARRAY) {
    return;
  }
  NtsArray *array = (NtsArray *)object;
  if (!nts_array_is_inline(array)) {
    nts_env->bytes_held -= (size_t)array->capacity * object->descriptor->size;
    /* The element block this array grew into, given back. Counted where it was
     * taken -- see `nts_array_reserve`. */
    nts_env->reclaimed++;
    nts_elements_free(array->elements);
    array->elements = 0;
  }
}

/* Every erased slot an object holds -- a map's keys and values, an erased
 * array's elements, an erased field (`erased_offsets`) -- handed to `each`
 * with `visit` passed through. The one enumeration of where an object keeps
 * `NtsValue`s: `nts_each_reference` visits the managed references in them and
 * `nts_release_foreign` gives back the handles, and a new kind of erased
 * storage added here reaches both. Inlined with each constant `each`, so the
 * collector's walks pay no call per slot. */
static inline __attribute__((always_inline)) void
nts_each_erased_slot(NtsHeader *object,
                     void (*each)(NtsValue *slot, void (*visit)(NtsHeader *)),
                     void (*visit)(NtsHeader *)) {
  const NtsDescriptor *descriptor = object->descriptor;
  /* A map's are in two heap arrays rather than at fixed offsets. Holes carry a
   * tag that is neither a reference nor a handle, so skipping them needs no
   * test of its own. */
  if (descriptor->kind == NTS_KIND_MAP) {
    NtsMap *map = (NtsMap *)object;
    /* A column that never held a pointer has nothing to visit: a table of
     * numbers dies without a walk. map-and-set spent 11% here, in this walk
     * and `nts_release_foreign`'s, over 256 numbers each. */
    if (map->holds & NTS_MAP_HOLDS_KEYS) {
      for (uint32_t at = 0; at < map->used; at++) {
        each(&map->keys[at], visit);
      }
    }
    if (map->holds & NTS_MAP_HOLDS_VALUES) {
      for (uint32_t at = 0; at < map->used; at++) {
        each(&map->values[at], visit);
      }
    }
    return;
  }
  if (descriptor->kind == NTS_KIND_ARRAY) {
    if (descriptor->erased) {
      NtsValue *slots = NTS_ITEMS((NtsArray *)object, NtsValue);
      for (uint32_t index = 0; index < object->length; index++) {
        each(&slots[index], visit);
      }
    }
    return;
  }
  for (uint32_t index = 0; index < descriptor->erased; index++) {
    each((NtsValue *)((unsigned char *)object +
                      descriptor->erased_offsets[index]),
         visit);
  }
}

/* An erased slot holding a C library's object -- a tag in the handle block --
 * given back through its family, the slot cleared first. */
static inline __attribute__((always_inline)) void
nts_release_handle_slot(NtsValue *slot, void (*unused)(NtsHeader *)) {
  (void)unused;
  NtsValue held = nts_value_load(slot);
  if (NTS_TAG_IS_HANDLE(held.tag) && nts_value_native(held)) {
    slot->tag = NTS_TAG_UNDEFINED;
    nts_value_release(held);
  }
}

/* A managed reference an erased slot holds, handed to `visit`. */
static inline __attribute__((always_inline)) void
nts_visit_managed(NtsValue *slot, void (*visit)(NtsHeader *)) {
  NtsValue held = nts_value_load(slot);
  if (NTS_TAG_IS_MANAGED(nts_value_tag(held)) && nts_value_reference(held)) {
    visit(nts_value_reference(held));
  }
}

/* A foreign release can enter program code. Its calls and catches belong to
 * that entry, not to the throw whose cleanup may have started this release.
 * Keep the outer payload's existing ownership here until normal return.
 *
 * This is also a native callback boundary: an escaping throw must not jump
 * past a release's C frames to a waiting outer landing. Count that frame
 * directly, rather than calling nts_callback_leave: a release does not end a
 * host-loop turn and must not introduce a microtask checkpoint. */
static void nts_call_foreign_release(void (*release)(void *), void *object) {
  NtsEnvironment *environment = nts_env;
  int raising = environment->raising;
  NtsValue raised = nts_value_load(&environment->raised);
  environment->raising = 0;
  environment->raised = nts_value_of_undefined();
  environment->in_callback++;
  release(object);
  if (environment->raising) {
    nts_uncaught(nts_raise_take(), NULL);
  }
  environment->in_callback--;
  environment->raised = raised;
  environment->raising = raising;
}

/* Give up the foreign objects an object's fields hold. Each slot is cleared
 * before its release runs, so a release that reaches back into this runtime
 * finds nothing to give up twice. What a descriptor with such fields names as
 * its `release_foreign`. */
void nts_release_foreign(NtsHeader *object) {
  const NtsDescriptor *descriptor = object->descriptor;
  /* The handles its erased slots hold. `nts_each_reference` visits managed
   * references only, and a handle is not one: a container's own death gives
   * them back here, where the typed foreign slots are. A box used to be
   * managed, and its finalizer did this. */
  nts_each_erased_slot(object, nts_release_handle_slot, 0);
  /* An array of them: every element, through the one slot's family. */
  if (descriptor->kind == NTS_KIND_ARRAY &&
      descriptor->element == NTS_ARRAY_FOREIGN) {
    NtsArray *array = (NtsArray *)object;
    void **items = NTS_ITEMS(array, void *);
    const NtsFamilyOps *ops = descriptor->foreign_slots[0].ops;
    for (uint32_t at = 0; at < array->header.length; at++) {
      void *held = items[at];
      if (held) {
        items[at] = 0;
        nts_call_foreign_release(ops->release, held);
      }
    }
    return;
  }
  for (uint32_t index = 0; index < descriptor->foreign; index++) {
    const NtsForeignSlot *slot = &descriptor->foreign_slots[index];
    void **field = (void **)((unsigned char *)object + slot->offset);
    void *held = *field;
    if (held) {
      *field = 0;
      nts_call_foreign_release(slot->ops->release, held);
    }
  }
}

#if NTS_POISON
/* Whether a layout can hold foreign contents at all, from its tables: the
 * question `release_foreign` answers, asked again only to check that a
 * descriptor answered it. A fixed object with no erased or foreign fields
 * cannot hold a handle; maps hold tags in implicit columns, and foreign arrays
 * have an implicit family slot. */
static bool nts_has_foreign_contents(const NtsDescriptor *descriptor) {
  return descriptor->erased || descriptor->foreign ||
         descriptor->kind == NTS_KIND_MAP ||
         (descriptor->kind == NTS_KIND_ARRAY &&
          descriptor->element == NTS_ARRAY_FOREIGN);
}
#endif

/* Give up an object's foreign contents, through what its descriptor names
 * (`release_foreign`). NULL is a layout that holds nothing foreign, so a free
 * of one pays one load and one branch here. Inline, so a layout that names its
 * own pays one test and one call where it is freed. */
static inline void nts_give_up_foreign(NtsHeader *object) {
  const NtsDescriptor *descriptor = object->descriptor;
  if (descriptor->release_foreign) {
    descriptor->release_foreign(object);
  }
#if NTS_POISON
  /* A descriptor written by hand can leave the field out, and then every
   * handle its objects held would be kept for ever without a word. */
  else if (nts_has_foreign_contents(descriptor)) {
    fprintf(stderr,
            "nts: descriptor %s holds foreign contents and names no "
            "release_foreign\n",
            descriptor->name ? descriptor->name : "(unnamed)");
    abort();
  }
#endif
}

/* Reclaim an object: what hangs off it, then the block itself.
 *
 * Inline where it is called: every death ends here, and as a call of its own
 * it cost `release-acyclic` 2% more instructions than the same work folded into
 * `nts_destroy`'s loop, which the optimiser stops doing by itself as soon as
 * this body grows by a branch. */
static inline __attribute__((always_inline)) void nts_free(NtsHeader *object) {
  const NtsDescriptor *descriptor = object->descriptor;
  nts_give_up_foreign(object);
  /* These layouts keep all storage in their own block. Other kinds retain
   * their existing backing-store/finalizer dispatch. */
  if (descriptor->kind != NTS_KIND_OBJECT &&
      descriptor->kind != NTS_KIND_TUPLE && descriptor->kind != NTS_KIND_VIEW) {
    nts_free_storage(object);
  }
  nts_free_block(object);
}

/* The end of a death a generated typed release ran itself (see the header).
 * What `nts_free` does for such a layout, without asking its descriptor:
 * `release_foreign` is NULL and the kind keeps no storage outside the block,
 * which is what made the layout eligible. `nts_free_block` keeps its
 * `NTS_POISON` checks: a heap death inside a region's call, and a block still
 * buffered as a candidate, which an acyclic layout never is. */
void nts_object_reclaim(NtsHeader *object) {
  nts_env->reclaimed++;
#ifdef NTS_COUNT_OPERATIONS
  nts_env->typed_deaths++;
#endif
#if NTS_POISON
  if ((object->flags & NTS_DYING) == 0 || object->reserved != 0 ||
      object->descriptor->cyclic || object->descriptor->release_foreign ||
      (object->descriptor->kind != NTS_KIND_OBJECT &&
       object->descriptor->kind != NTS_KIND_TUPLE)) {
    fprintf(stderr, "nts: a typed release reclaimed %s, which it cannot own\n",
            object->descriptor->name ? object->descriptor->name : "(unnamed)");
    abort();
  }
#endif
  nts_free_block(object);
}

/* A fixed-layout object: the descriptor knows its whole size, and `length` is
 * not a count of anything. Zeroed, so a field is never read before it is
 * written -- the compiler emits a store for every field of a literal, but a
 * partially-built object is observable through a call made in the middle of
 * one. */
NtsHeader *nts_object_new(const NtsDescriptor *descriptor) {
  NtsHeader *object = (NtsHeader *)nts_alloc(descriptor->size);
  memset(object, 0, descriptor->size);
  object->descriptor = descriptor;
  /* One reference: the caller's. */
  object->reserved = nts_fresh_count();
  nts_note_allocation();
  return object;
}

/* `nts_object_new` from a cohort's region: the site names the region's box
 * (`OpKind::ObjectNew`'s `region`), and the object is immortal until the
 * region's reset. */
#ifdef NTS_PROVIDER_RC
NtsHeader *nts_object_new_in(NtsHeader *box, const NtsDescriptor *descriptor) {
  NtsRegion *region = nts_region_of_box(box);
  NtsHeader *object = (NtsHeader *)nts_alloc_in(region, descriptor->size);
  memset(object, 0, descriptor->size);
  object->descriptor = descriptor;
  object->reserved = (uintptr_t)NTS_IMMORTAL;
  nts_note_allocation_in(region);
  return object;
}
#else
NtsHeader *nts_object_new_in(NtsHeader *box, const NtsDescriptor *descriptor) {
  (void)box;
  return nts_object_new(descriptor);
}
#endif

/* Reference counting. The count lives in the header's
 * provider-reserved word, which is unused under NoGC and is this under RC.
 *
 * Not atomic. A runtime owns its heap and a managed reference does
 * not cross between runtimes, so the count is only ever touched by one thread.
 * Making it atomic would cost every retain a locked instruction to defend
 * against sharing the design does not permit.
 *
 * **Small enough to inline, and the operation counters only where they are
 * read.** A program links the runtime with LTO (`compile_flags::LTO`), which
 * inlines a function this size into every call site, C and LLVM alike, and
 * not one carrying the whole release. So `nts_retain` and `nts_release` decide
 * the common case themselves and hand the rest to `nts_release_counted`. The
 * counts of retains and releases are what `tooling/memory` measures, and
 * nothing else reads them: they build under `NTS_COUNT_OPERATIONS`, which that
 * harness sets, and a shipped program does not pay a store per operation for
 * them. The memory study measured the two together at -27% on
 * `map-entries-top-k`, -10% on `awfy-bounce` and -8% on `json-parse`. */
void nts_retain(NtsHeader *object) {
#ifdef NTS_COUNT_OPERATIONS
  nts_env->retains++;
#endif
  if (!object || object->reserved == NTS_IMMORTAL ||
      (object->flags & NTS_DYING) != 0) {
    return;
  }
  object->reserved++;
  /* A reference was added, so this is reachable from somewhere and is not a
   * candidate for anything. */
  object->flags = (object->flags & ~NTS_COLOR_MASK) | NTS_BLACK;
}

/* The families whose objects hold closures the program lent them, by
 * `NTS_FAMILY_*` (see `NtsHolders`). Set once, before the program runs. */
static const NtsHolders *nts_holders[NTS_FAMILIES];

void nts_register_holders(uint32_t family, const NtsHolders *holders) {
  if (family < NTS_FAMILIES) {
    nts_holders[family] = holders;
  }
}

/* A node: the collector's stand-in for a foreign object while it holds a lent
 * closure. Nothing allocates one of these as an object; the family does, with
 * this descriptor in its header, and the collector recognises it by address.
 * Cyclic, since holding is what puts it in a cycle. */
const NtsDescriptor nts_holder_descriptor = {
    .kind = NTS_KIND_OBJECT,
    .cyclic = 1,
    .name = "holder",
    .element = NTS_ARRAY_UNKNOWN,
};

static bool nts_is_holder(const NtsHeader *object) {
  return object->descriptor == &nts_holder_descriptor;
}

/* Which references a walk wants. Two questions with two answers, asked
 * explicitly at every call rather than read off the collector's state:
 *
 * - `NTS_EDGES_OWNED`: the references an object gives up when it dies --
 *   its reference and erased slots. What destruction releases.
 * - `NTS_EDGES_TRACED`: those, and the edges through a foreign object that
 *   holds a lent closure -- a foreign slot to the object's node, and a node to
 *   each closure it holds. What the collector's four walks follow. A node is
 *   traced and never released by this runtime, and a foreign slot is released
 *   by `nts_release_foreign`, not here; so destruction must not see these
 *   edges, and the collector must. */
typedef enum { NTS_EDGES_OWNED, NTS_EDGES_TRACED } NtsEdges;

/* A traced object's edges through the foreign objects it holds: each slot
 * whose family holds closures, to that object's node, where it has one. */
static void nts_each_holder(NtsHeader *object, void (*visit)(NtsHeader *)) {
  const NtsDescriptor *descriptor = object->descriptor;
  /* An array of them: each element, when its family holds closures. */
  if (descriptor->kind == NTS_KIND_ARRAY &&
      descriptor->element == NTS_ARRAY_FOREIGN) {
    uint32_t family = descriptor->foreign_slots[0].family;
    const NtsHolders *holders =
        family < NTS_FAMILIES ? nts_holders[family] : NULL;
    if (holders == NULL) {
      return;
    }
    const NtsArray *array = (const NtsArray *)object;
    void **items = NTS_ITEMS(array, void *);
    for (uint32_t at = 0; at < array->header.length; at++) {
      NtsHeader *node = items[at] ? holders->node(items[at]) : NULL;
      if (node != NULL) {
        visit(node);
      }
    }
    return;
  }
  for (uint32_t index = 0; index < descriptor->foreign; index++) {
    const NtsForeignSlot *slot = &descriptor->foreign_slots[index];
    const NtsHolders *holders =
        slot->family < NTS_FAMILIES ? nts_holders[slot->family] : NULL;
    void *held = *(void **)((unsigned char *)object + slot->offset);
    if (holders == NULL || held == NULL) {
      continue;
    }
    NtsHeader *node = holders->node(held);
    if (node != NULL) {
      visit(node);
    }
  }
}

/* Every reference an object holds, handed one at a time to `visit`.
 *
 * The four walks the collector does and the one destruction does differ only
 * in what they do with each child, so the walking is written once; which
 * references count as its children is `edges`. */
static void nts_each_reference(NtsHeader *object, void (*visit)(NtsHeader *),
                               NtsEdges edges) {
  const NtsDescriptor *descriptor = object->descriptor;
  /* An emptied shell (`nts_destroy`) has given its contents back, so its
   * slots name objects that may be gone. Nothing reaches one -- its count is
   * zero and only the candidate buffer names it, which the collector empties
   * without walking it -- so a collector's walk arriving here is a defect, and
   * walking on would read freed memory. Stopped by name instead. The owned
   * walk that released its contents is the one walk it gets. */
  if (edges == NTS_EDGES_TRACED &&
      (object->flags & (NTS_DYING | NTS_BUFFERED)) ==
          (NTS_DYING | NTS_BUFFERED)) {
    fprintf(stderr, "nts: the cycle collector walked into an emptied object "
                    "it has yet to free\n");
    abort();
  }
  if (edges == NTS_EDGES_TRACED) {
    if (nts_is_holder(object)) {
      nts_holders[object->length]->each_held(object, visit);
      return;
    }
    nts_each_holder(object, visit);
  }
  if (descriptor->references == 0 && descriptor->erased == 0) {
    /* A slice's one edge, to the string it retains. Strings form no cycle,
     * but one can be a cycle's garbage, and the collector frees what it
     * gathers without releasing anything (`nts_collect_pass`): through this
     * edge, trial deletion takes the slice's reference from the retained
     * string's count, so that string is gathered with the garbage when
     * nothing else holds it, and otherwise keeps a count that no longer
     * names the freed slice. */
    if (descriptor->kind == NTS_KIND_STRING &&
        (object->flags & NTS_STRING_SLICE) != 0) {
      visit((NtsHeader *)((NtsStringSlice *)object)->owner);
    }
    return;
  }
  if (edges == NTS_EDGES_TRACED && descriptor->trace_fields) {
    descriptor->trace_fields(object, visit);
    return;
  }
  /* The references in its erased slots -- a map's, an erased array's, an
   * erased field's -- through the one enumeration of them. A handle in one is
   * not visited: it is not an object of this heap. Where a handle's family
   * holds a managed object of ours (a GObject subclass's fields), that edge is
   * the holder mechanism's (`nts_is_holder`), not this walk's; a family that
   * held one some other way would be a cycle this walk cannot see. */
  if (descriptor->kind == NTS_KIND_MAP ||
      (descriptor->kind == NTS_KIND_ARRAY && descriptor->erased)) {
    nts_each_erased_slot(object, nts_visit_managed, visit);
    return;
  }
  if (descriptor->kind == NTS_KIND_ARRAY) {
    NtsHeader **slots = NTS_ITEMS((const NtsArray *)object, NtsHeader *);
    for (uint32_t index = 0; index < object->length; index++) {
      if (slots[index]) {
        visit(slots[index]);
      }
    }
    return;
  }
  for (uint32_t index = 0; index < descriptor->references; index++) {
    unsigned char *slot = (unsigned char *)object + descriptor->offsets[index];
    NtsHeader *child = *(NtsHeader **)slot;
    if (child) {
      visit(child);
    }
  }
  /* And the slots whose contents decide whether they are references at all.
   *
   * The generic destruction fallback and all four passes of the cycle
   * collector share this traversal. Generated contents callbacks use the same
   * managed-tag and non-null test. That is the reason an erased value is
   * stored whole rather than decomposed into a tag beside a typed slot at every
   * kind of storage -- one concept here, against a parallel tag slot in object
   * layout, array layout, globals and closure captures. */
  nts_each_erased_slot(object, nts_visit_managed, visit);
}

/* The collector's walks over one object's traced edges. A fixed layout with
 * a generated `trace_fields`, no foreign slot and no holder is the common
 * case, and it goes straight to its generated walk; that is the same edges in
 * the same order that `nts_each_reference` reaches for it, past checks that
 * cannot apply. An emptied shell is not that case, so the generic walk still
 * stops it by name. Everything else -- arrays, maps, holders, foreign slots --
 * is the generic walk. */
static inline __attribute__((always_inline)) void
nts_each_traced(NtsHeader *object, void (*visit)(NtsHeader *)) {
  const NtsDescriptor *descriptor = object->descriptor;
  if (descriptor->trace_fields && descriptor->foreign == 0 &&
      (object->flags & (NTS_DYING | NTS_BUFFERED)) !=
          (NTS_DYING | NTS_BUFFERED) &&
      !nts_is_holder(object)) {
    descriptor->trace_fields(object, visit);
    return;
  }
  nts_each_reference(object, visit, NTS_EDGES_TRACED);
}
