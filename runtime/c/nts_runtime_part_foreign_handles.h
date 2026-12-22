/* Foreign handles. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* How each family of the handle block counts its handles, indexed by
 * `NTS_HANDLE_FAMILY`: filled by the family's support file, empty until then.
 */
typedef struct NtsHandleCounting {
  void (*retain)(void *);
  void (*release)(void *);
  const char *name;
} NtsHandleCounting;

static NtsHandleCounting nts_handle_families[NTS_HANDLE_FAMILIES];

/* Whether a handle has been counted yet. A family registered after that is
 * *too late* -- a registration that runs in the wrong place, where a family
 * never registered is a support file not linked -- and the two aborts say
 * different things. Set on the handle path only, so a value that is not a
 * handle pays nothing for it. */
static bool nts_handles_counted;

void nts_handle_family_register(uint32_t tag, void (*retain)(void *),
                                void (*release)(void *), const char *name) {
  if (!NTS_TAG_IS_HANDLE(tag) || !retain || !release) {
    fprintf(stderr,
            "nts: handle family %s registered at tag %u, which is not "
            "one of the handle block's\n",
            name, tag);
    abort();
  }
  NtsHandleCounting *slot = &nts_handle_families[NTS_HANDLE_FAMILY(tag)];
  if (slot->retain) {
    fprintf(stderr, "nts: handle family %s registered twice\n", name);
    abort();
  }
  if (nts_handles_counted) {
    fprintf(stderr,
            "nts: handle family %s registered too late, after values were "
            "already counted; register it from a load-time constructor\n",
            name);
    abort();
  }
  *slot = (NtsHandleCounting){retain, release, name};
}

#ifdef NTS_PROVIDER_RC
/* How a handle value is counted, or an abort naming the tag nothing
 * registered. Never a no-op: a release that did nothing would leak, and a
 * retain that did nothing would let the handle be freed under its holder. */
static const NtsHandleCounting *nts_handle_counting(uint32_t tag) {
  nts_handles_counted = true;
  const NtsHandleCounting *counting =
      &nts_handle_families[NTS_HANDLE_FAMILY(tag)];
  if (!counting->retain) {
    fprintf(stderr,
            "nts: a handle value with tag %u, and no family registered how to "
            "count it -- its support file registers it from a load-time "
            "constructor, so this one is not linked\n",
            tag);
    abort();
  }
  return counting;
}
#endif

void nts_template_reflection(NtsValue value) {
  const NtsHeader *object = NTS_TAG_IS_MANAGED(nts_value_tag(value))
                                ? nts_value_reference(value)
                                : NULL;
  if (object && object->descriptor->kind == NTS_KIND_ARRAY &&
      (object->flags & NTS_ARRAY_IMMUTABLE)) {
    fflush(stdout);
    fputs("nts: refused at run time: reflecting on a cooked-only template "
          "object\n",
          stderr);
    abort();
  }
}

NtsArray *nts_array_writable(NtsArray *array) {
  if (array && (array->header.flags & NTS_ARRAY_IMMUTABLE)) {
    fflush(stdout);
    fputs("nts: refused at run time: converting an immutable template object "
          "to writable array storage\n",
          stderr);
    abort();
  }
  return array;
}

void nts_handle_check(uint32_t found, uint32_t wanted) {
  if (found == wanted || found == NTS_TAG_UNDEFINED || found == NTS_TAG_NULL) {
    return;
  }
  if (found == NTS_TAG_OBJECT) {
    fprintf(stderr,
            "nts: a handle of tag %u arrived boxed, where a value holds it "
            "tagged; only a promise still boxes a handle, and moving it to "
            "the tag is the migration that was deferred\n",
            wanted);
  } else {
    fprintf(stderr,
            "nts: a handle of tag %u was read back from a value with tag %u\n",
            wanted, found);
  }
  abort();
}

/* Claim and give up what an erased value holds. */
void nts_value_retain(NtsValue value) {
  uint32_t tag = nts_value_tag(value);
  if (NTS_TAG_IS_MANAGED(tag) && nts_value_reference(value)) {
    nts_retain(nts_value_reference(value));
  }
#ifdef NTS_PROVIDER_RC
  /* Only where references are counted: without it nothing counted a handle
   * in, so nothing may count one out. */
  else if (NTS_TAG_IS_HANDLE(tag) && nts_value_native(value)) {
    nts_handle_counting(tag)->retain(nts_value_native(value));
  }
#endif
}

#ifdef NTS_PROVIDER_RC
/* A handle's release, out of line for the reason `nts_release_counted` is: kept
 * inline it made `nts_value_release` too large for LTO to inline into the
 * program, so every release of an erased value -- nearly always a managed
 * reference -- paid a call for the rare foreign one. */
static NTS_NOINLINE void nts_value_release_handle(uint32_t tag, void *native) {
  nts_call_foreign_release(nts_handle_counting(tag)->release, native);
}
#endif

void nts_value_release(NtsValue value) {
  uint32_t tag = nts_value_tag(value);
  if (NTS_TAG_IS_MANAGED(tag) && nts_value_reference(value)) {
    nts_release(nts_value_reference(value));
  }
#ifdef NTS_PROVIDER_RC
  /* Only where references are counted: without it nothing counted a handle
   * in, so nothing may count one out. */
  else if (NTS_TAG_IS_HANDLE(tag) && nts_value_native(value)) {
    nts_value_release_handle(tag, nts_value_native(value));
  }
#endif
}
