/* Diagnostics. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

_Noreturn void nts_no_arm(const char *member) {
  fprintf(stderr,
          "nts: reading `%s` through a value no arm of its chain recognised; "
          "the set of inhabiting layouts was not an over-approximation\n",
          member);
  abort();
}

_Noreturn void nts_refused(const NtsString *what) {
  NTS_NOT_REFUSED(what);
  fflush(stdout);
  fputs("nts: refused at run time: ", stderr);
  for (uint32_t at = 0; what && at < what->length; at++) {
    fputc((int)nts_unit(what, at), stderr);
  }
  fputc('\n', stderr);
  abort();
}

_Noreturn void nts_assertion_failed(const NtsString *what) {
  NTS_NOT_REFUSED(what);
  fflush(stdout);
  fputs("nts: refused: ", stderr);
  for (uint32_t at = 0; what && at < what->length; at++) {
    fputc((int)nts_unit(what, at), stderr);
  }
  fputc('\n', stderr);
  exit(EXIT_FAILURE);
}

_Noreturn void nts_no_arm_of(NtsValue subject, const NtsString *member) {
  NTS_NOT_REFUSED(member);
  const char *name = "a value with no descriptor";
  if (NTS_TAG_IS_MANAGED(nts_value_tag(subject))) {
    const NtsHeader *header = (const NtsHeader *)nts_value_reference(subject);
    if (header != 0 && header->descriptor != 0 &&
        header->descriptor->name != 0) {
      name = header->descriptor->name;
    }
  }
  fputs("nts: calling `", stderr);
  /* Unit by unit, as `nts_uncaught` prints its detail: a managed string is not
     NUL-terminated and converting it here would allocate on the abort path. */
  if (member != 0) {
    for (uint32_t at = 0; at < member->length; at++) {
      fputc((int)nts_unit(member, at), stderr);
    }
  }
  fprintf(stderr,
          "` on a value no arm of its chain recognised -- it is `%s`, tag %u, "
          "and the set of inhabiting classes did not list it\n",
          name, nts_value_tag(subject));
  abort();
}

bool nts_presence_has_error_message(const NtsHeader *object) {
  return (object->flags & NTS_TWO_BYTE) != 0u;
}

void nts_presence_set_error_message(NtsHeader *object) {
  object->flags |= NTS_TWO_BYTE;
}

bool nts_uncaught_reports_to_process(void) {
  return nts_env->landing == NULL && nts_env->in_callback == 0;
}

_Noreturn void nts_uncaught(NtsValue value, const NtsString *detail) {
  NTS_NOT_REFUSED(detail);
  if (detail == NULL && (nts_value_tag(value) == NTS_TAG_OBJECT ||
                         nts_value_tag(value) == NTS_TAG_FUNCTION)) {
    const NtsHeader *object = nts_value_reference(value);
    if (object && object->descriptor && object->descriptor->message_offset) {
      memcpy(&detail, (const char *)object + object->descriptor->message_offset,
             sizeof(detail));
    }
  }
  /* An embedder with somewhere to put it gets it, and the process survives.
     Popped here rather than by the caller, because the caller is reached by a
     jump and the frame it lands in is no longer the innermost one. */
  /* A callback's throw stops here rather than jumping over the C frames that
     called it. There is nowhere to deliver it to: a C function pointer's
     signature has no error channel, and inventing a return value would be
     worse than stopping -- a comparator that answers 0 because it failed sorts
     the array wrongly and says nothing. */
  if (nts_env->in_callback != 0) {
    fputs("nts: a callback threw across a C boundary that cannot carry it: ",
          stderr);
    if (detail) {
      for (uint32_t at = 0; at < detail->length; at++) {
        fputc((int)nts_unit(detail, at), stderr);
      }
    } else {
      fputs("(no message)", stderr);
    }
    fputc('\n', stderr);
    /* `exit` for the reasons the uncaught path below gives -- an observable
       status and a flushed `stdout` -- and status 1 because from the outside
       this *is* an uncaught throw. What differs is only that it could not be
       offered to a landing first. */
    exit(1);
  }
  NtsLanding *landing = nts_env->landing;
  if (landing) {
    nts_env->landing = landing->previous;
    landing->thrown = value;
    landing->detail = detail;
    longjmp(landing->frame, 1);
  }
  fputs("nts: uncaught ", stderr);
  const NtsString *text = NULL;
  switch (nts_value_tag(value)) {
  case NTS_TAG_STRING:
    text = (const NtsString *)nts_value_reference(value);
    break;
  case NTS_TAG_NUMBER:
    fprintf(stderr, "%g", nts_value_number(value));
    break;
  case NTS_TAG_BOOLEAN:
    fputs(nts_value_boolean(value) ? "true" : "false", stderr);
    break;
  case NTS_TAG_UNDEFINED:
    fputs("undefined", stderr);
    break;
  case NTS_TAG_NULL:
    fputs("null", stderr);
    break;
  default: {
    /* The descriptor owns both the class name and the fixed message projection.
     * A synchronous throw and an unhandled promise reason are described here.
     */
    const NtsHeader *object = nts_value_reference(value);
    const char *class_name =
        object && object->descriptor ? object->descriptor->name : NULL;
    fputs(class_name ? class_name : "[object]", stderr);
    if (detail) {
      fputs(": ", stderr);
      text = detail;
    }
    break;
  }
  }
  if (text) {
    /* Narrow strings are the common case and the only one worth spelling
     * carefully; a wide one is dumped as its code units rather than not at
     * all. */
    for (uint32_t at = 0; at < text->length; at++) {
      fputc((int)nts_unit(text, at), stderr);
    }
  }
  fputc('\n', stderr);
  /* `exit` rather than `abort`, on two counts. Node ends an uncaught throw with
   * status 1, and an exit status is observable, so the differential would read
   * 134 against its 1. And `abort` does not flush: anything the program had
   * already written to a buffered `stdout` would be lost, while node prints it.
   * The other aborts in this file are compiler or runtime invariants, where a
   * core file is the point; this one is a program doing something the language
   * allows. */
  exit(1);
}

bool nts_is_class(NtsValue value, const NtsDescriptor *klass) {
  if (!NTS_TAG_IS_MANAGED(nts_value_tag(value))) {
    return false;
  }
  const NtsHeader *object = nts_value_reference(value);
  return object && object->descriptor == klass;
}

double nts_promise_state(const NtsPromise *promise) {
  return promise ? (double)promise->state : (double)NTS_PROMISE_PENDING;
}

bool nts_is_buffer(NtsValue value) {
  if (!NTS_TAG_IS_MANAGED(nts_value_tag(value))) {
    return false;
  }
  const NtsHeader *object = nts_value_reference(value);
  return object && object->descriptor &&
         object->descriptor->kind == NTS_KIND_BUFFER;
}

/* An erased value read back as an array of erased values -- `h as unknown[]`,
 * or an `unknown[]` slot's value out of an `unknown` -- which is a claim about
 * the array's elements the object may not keep: an `unknown` can hold any
 * array, and a `number[]` is eight-byte doubles where this reads sixteen-byte
 * values. A write through the claim stored a value's bits into a double's slot.
 * So the claim is checked, as an unerase to a class is, and anything other than
 * an array of values stops by name. NULL is the absent value a nullable array
 * is. Hands back the same array without retaining it. */
NtsArray *nts_array_of_values(NtsArray *array) {
  if (!array) {
    return NULL;
  }
  const NtsDescriptor *descriptor = array->header.descriptor;
  if (descriptor->kind == NTS_KIND_ARRAY && descriptor->erased) {
    return array;
  }
  fflush(stdout);
  fputs("nts: refused at run time: an array read as `unknown[]` whose "
        "elements are not erased values, which this compiler holds as "
        "another kind of element\n",
        stderr);
  abort();
}

bool nts_is_array(NtsValue value) {
  if (!NTS_TAG_IS_MANAGED(nts_value_tag(value))) {
    return false;
  }
  const NtsHeader *object = nts_value_reference(value);
  if (!object || !object->descriptor) {
    return false;
  }
  return object->descriptor->kind == NTS_KIND_ARRAY ||
         object->descriptor->kind == NTS_KIND_TUPLE;
}

/* A `const` read through a closure before its declaration ran.
 *
 *     const read = () => later;   // the cell exists, holding nothing
 *     run(read);                  // <- here
 *     const later = 1;
 *
 * JavaScript throws a `ReferenceError`. Nothing here throws, so this stops the
 * program and names the variable rather than letting the read answer with the
 * zero the cell still holds. */
void nts_cell_unready(const char *name) {
  fprintf(stderr, "nts: `%s` was read before its declaration ran\n", name);
  abort();
}

/* Keep the boxed formatter out of the other erased arms' frame. */
static NTS_NOINLINE NtsString *nts_boxed_bigint_to_string(NtsValue value) {
  return nts_bigint_to_string(
      nts_bigint_unbox((const NtsBigIntBox *)nts_value_reference(value)));
}

/* The tag is selected by the caller. A string value already owns its text;
 * retain it so the caller receives an owned result, like the other cases. */
static inline __attribute__((always_inline)) NtsString *
nts_primitive_to_string(NtsValue value, uint32_t tag) {
  switch (tag) {
  case NTS_TAG_UNDEFINED:
    return nts_string_from_utf8("undefined", 9);
  case NTS_TAG_NULL:
    return nts_string_from_utf8("null", 4);
  case NTS_TAG_BOOLEAN:
    return nts_bool_to_string(nts_value_boolean(value));
  case NTS_TAG_NUMBER:
    return nts_number_to_string(nts_value_number(value));
  case NTS_TAG_BIGINT:
    return nts_boxed_bigint_to_string(value);
  case NTS_TAG_STRING: {
    NtsString *text = (NtsString *)nts_value_reference(value);
    nts_retain((NtsHeader *)text);
    return text;
  }
  default:
    abort();
  }
}

/* `String(v)` where `v` carries its own tag. Primitives spell themselves;
 * objects ask their descriptor, whose selected printer can return a null
 * string placeholder with a language raise pending, or the refused string
 * where the text it builds would pass the limit. Forward both unchanged:
 * only the compiled conversion boundary takes and throws that payload, and
 * tests for the refusal.
 *
 * A successful result is owned. */
static const NtsPrimitiveMethods *
nts_descriptor_primitive(const NtsDescriptor *descriptor) {
  return descriptor && (descriptor->flags & NTS_DESC_PRIMITIVE)
             ? &((const NtsPrimitiveDescriptor *)descriptor)->methods
             : NULL;
}

static inline __attribute__((always_inline)) NtsString *
nts_print_value(NtsValue value, bool explicit_string) {
  uint32_t tag = nts_value_tag(value);
  switch (tag) {
  case NTS_TAG_UNDEFINED:
  case NTS_TAG_NULL:
  case NTS_TAG_BOOLEAN:
  case NTS_TAG_NUMBER:
  case NTS_TAG_BIGINT:
  case NTS_TAG_STRING:
    return nts_primitive_to_string(value, tag);
  /* `SymbolDescriptiveString` -- `"Symbol("`, the description, `")"`. The one
   * conversion the language allows *only* through `String`: `sym + ""` throws
   * a TypeError by 13.15.3, so no implicit coercion reaches here and this arm
   * is reached solely by a `String()` the source wrote.
   *
   * Its typed sibling has existed for a while; what was missing was this one,
   * for a symbol arriving in an erased slot. `String(type)` where
   * `type: string | symbol` is node's `events`, and it is under
   * `MaxListenersExceededWarning`, `warnMaxListenersExceeded`, `addListener`
   * and therefore `EventEmitter#on`. */
  case NTS_TAG_SYMBOL:
    if (!explicit_string) {
      nts_raise((NtsValue){NTS_TAG_SYMBOL_TEXT_ERROR, 0});
      return NULL;
    }
    return nts_symbol_to_string((const NtsSymbol *)nts_value_reference(value));
  /* An object or a function prints as its type says it does
   * (`NtsDescriptor.to_string`), and a type no one taught to print stops by
   * name rather than answering `"[object Object]"` for it. */
  case NTS_TAG_OBJECT:
  case NTS_TAG_FUNCTION: {
    NtsHeader *object = nts_value_reference(value);
    if (object && object->descriptor && object->descriptor->to_string) {
      return object->descriptor->to_string(object);
    }
    fprintf(stderr,
            NTS_REFUSED "String() of `%s`, whose type says nothing "
                        "about how it prints\n",
            object && object->descriptor && object->descriptor->name
                ? object->descriptor->name
                : "?");
    abort();
  }
  default:
    fprintf(stderr,
            NTS_REFUSED "String() of tag %u, which the lowering should have "
                        "refused\n",
            tag);
    abort();
  }
}

NtsString *nts_value_to_string(NtsValue value) {
  return nts_print_value(value, true);
}

NtsString *nts_value_to_implicit_string(NtsValue value) {
  return nts_print_value(value, false);
}

static bool nts_primitive_result(NtsValue value) {
  return value.tag != NTS_TAG_OBJECT && value.tag != NTS_TAG_FUNCTION &&
         !NTS_TAG_IS_HANDLE(value.tag);
}

NtsValue nts_to_primitive(NtsValue value, int32_t hint) {
  if (nts_primitive_result(value)) {
    nts_value_retain(value);
    return value;
  }
  if (!NTS_TAG_IS_MANAGED(value.tag)) {
    nts_value_retain(value);
    return value;
  }
  NtsHeader *object = nts_value_reference(value);
  const NtsPrimitiveMethods *methods =
      nts_descriptor_primitive(object->descriptor);
  const int32_t attempts = (hint & 4) ? 1 : 2;
  hint &= 3;
  const bool string_first =
      hint == 2 || (hint == 0 && methods && methods->default_string);
  for (int32_t attempt = 0; attempt < attempts; ++attempt) {
    const bool string = string_first != (attempt != 0);
    NtsValue result;
    if (string && (!methods || !methods->to_string)) {
      NtsString *text = methods && methods->printer
                            ? methods->printer(object)
                            : nts_value_to_string(value);
      result = text ? (NtsValue){NTS_TAG_STRING, (uintptr_t)text}
                    : (NtsValue)NTS_VALUE_UNDEFINED;
    } else {
      NtsPrimitiveEntry entry =
          methods ? (string ? methods->to_string : methods->value_of) : NULL;
      if (!entry) {
        continue;
      }
      result = (NtsValue)NTS_VALUE_UNDEFINED;
      entry(object, &result);
    }
    if (nts_raising() || nts_primitive_result(result)) {
      return result;
    }
    nts_value_release(result);
  }
  nts_value_retain(value);
  return value;
}

NtsString *nts_coercing_object_to_string(NtsHeader *object) {
  NtsValue result =
      nts_to_primitive(nts_value_of_reference(object, NTS_TAG_OBJECT), 2);
  if (nts_raising()) {
    nts_value_release(result);
    return NULL;
  }
  if (!nts_primitive_result(result)) {
    nts_value_release(result);
    nts_raise((NtsValue){NTS_TAG_OBJECT_PRIMITIVE_ERROR, 0});
    return NULL;
  }
  if (result.tag == NTS_TAG_STRING) {
    return nts_value_reference(result);
  }
  NtsString *text = nts_value_to_implicit_string(result);
  nts_value_release(result);
  return text;
}

/* `BigInt(x)` on a number, which is a conversion with a precondition.
 *
 * The specification throws a `RangeError` when the value is not an integer --
 * `BigInt(1.5)` is not `1n` -- so a plain cast would be a wrong answer rather
 * than a lossy one. There is no `throw` to raise here, and the same is true of
 * an index past the end of an array, so this refuses the way that does.
 *
 * The second bound is ours rather than the language's: this `bigint` is 128
 * bits, and a double above 2^127 has no value here to convert to. That is the
 * boundary `docs/language/numbers.md` argues for, refused where it is crossed
 * rather than wrapped silently. */
__int128 nts_bigint_from_number(double value) {
  if (!(value == nts_to_integer(value))) {
    fprintf(stderr, NTS_REFUSED "%g is not an integer, so it has no bigint\n",
            value);
    abort();
  }
  /* Asymmetric, because two's complement is. `1.7014118346046923e38` is
   * exactly 2^127, the largest signed 128-bit integer is 2^127 - 1, and
   * converting the accepted positive endpoint is undefined -- UBSan says so.
   * The negative endpoint is exactly representable and valid, and the next
   * double below +2^127 is valid, so the interval is closed on the left and
   * open on the right. Hex float literals rather than a decimal spelling
   * because the boundary is a power of two and this says which one. */
  if (!(value >= -0x1p127 && value < 0x1p127)) {
    fprintf(stderr, NTS_REFUSED "%g is outside the 128 bits a bigint has\n",
            value);
    abort();
  }
  return (__int128)value;
}

_Noreturn void nts_bounds(double index, uint32_t length) {
  fprintf(stderr, NTS_REFUSED "index %g is outside [0, %u)\n", index, length);
  abort();
}
