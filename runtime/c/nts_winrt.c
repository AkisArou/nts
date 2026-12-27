/* The Windows Runtime at the boundary: HSTRING, COM reference counts, class
 * activation and HRESULTs, for a program whose bindings call WinRT or COM.
 *
 * Declared in nts_runtime.h under `_WIN32`, so the Win64 signature table the
 * LLVM backend reads is clang's answer for these too; compiled only into a
 * Windows program. Everything the compiler emits calls these rather than the
 * Windows API directly, so the emitted code needs no Windows header. */
#include "nts_runtime.h"
#include "nts_runtime_storage.h"

#include <roapi.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <winstring.h>

/* The product's own from here on (nts_runtime.h's symbol region). */
NTS_RUNTIME_SYMBOLS_BEGIN

/* A `string` as an HSTRING for one call: a fast-pass reference
 * (`WindowsCreateStringReference`), which copies nothing and, once the pool
 * below holds a frame, allocates nothing -- over the string's own units when
 * it is stored two bytes wide, or over a copy widened into the frame when it
 * is stored one byte wide, as every ASCII string is. A callee that keeps the
 * string makes its own copy (`WindowsDuplicateString`), which is the
 * reference's contract. NULL is the empty HSTRING, which WinRT spells NULL
 * too. Given back by `nts_hstring_release` once the call returns.
 *
 * It was a copy (`WindowsCreateString`) of a copy (`nts_string_to_utf16`
 * widens a one-byte string into a `malloc`): a string argument cost 64-74 ns
 * on the VM where C making the same call through the same slot costs 22.
 *
 * The references in use are a list, and the one being released is found by
 * its handle rather than by assuming a fast-pass HSTRING is its header's
 * address, which is true and documented nowhere. The list is as long as the
 * strings one call passes. */
#define NTS_HSTRING_INLINE 64

typedef struct NtsHstringFrame {
  HSTRING_HEADER header;
  HSTRING handle;
  uint16_t *heap;
  struct NtsHstringFrame *next;
  uint16_t units[NTS_HSTRING_INLINE + 1];
} NtsHstringFrame;

static _Thread_local NtsHstringFrame *nts_hstring_free;
static _Thread_local NtsHstringFrame *nts_hstring_used;

void *nts_string_to_hstring(const NtsString *s) {
  NTS_NOT_REFUSED(s);
  if (s == 0 || s->length == 0) {
    return 0;
  }
  NtsHstringFrame *frame = nts_hstring_free;
  if (frame != 0) {
    nts_hstring_free = frame->next;
  } else if ((frame = nts_storage_runtime_alloc(sizeof *frame)) == 0) {
    fprintf(stderr, "nts: out of memory\n");
    abort();
  }
  frame->heap = 0;
  const uint16_t *units = 0;
  if ((s->flags & NTS_TWO_BYTE) != 0 && nts_str_terminate(s)) {
    units = NTS_ELEMENTS(s, uint16_t);
  } else {
    uint16_t *into = frame->units;
    if (s->length > NTS_HSTRING_INLINE &&
        (into = frame->heap =
             nts_storage_alloc(((size_t)s->length + 1u) * 2u)) == 0) {
      fprintf(stderr, "nts: out of memory\n");
      abort();
    }
    if (s->flags & NTS_TWO_BYTE) {
      memcpy(into, NTS_ELEMENTS(s, uint16_t), (size_t)s->length * 2u);
    } else {
      const unsigned char *bytes = NTS_ELEMENTS(s, unsigned char);
      for (uint32_t at = 0; at < s->length; at++) {
        into[at] = bytes[at];
      }
    }
    into[s->length] = 0;
    units = into;
  }
  HRESULT hr = WindowsCreateStringReference((const wchar_t *)units, s->length,
                                            &frame->header, &frame->handle);
  if (FAILED(hr)) {
    fprintf(stderr, "nts: WindowsCreateStringReference failed (0x%08lx)\n",
            (unsigned long)hr);
    abort();
  }
  frame->next = nts_hstring_used;
  nts_hstring_used = frame;
  return frame->handle;
}

void nts_hstring_release(const NtsString *s, void *h) {
  (void)s;
  if (h == 0) {
    return;
  }
  for (NtsHstringFrame **link = &nts_hstring_used; *link != 0;
       link = &(*link)->next) {
    NtsHstringFrame *frame = *link;
    if (frame->handle == (HSTRING)h) {
      *link = frame->next;
      nts_storage_free(frame->heap);
      frame->next = nts_hstring_free;
      nts_hstring_free = frame;
      return;
    }
  }
  fprintf(stderr, "nts: an HSTRING released that was not lent\n");
  abort();
}

void *nts_strings_to_hstrings(const NtsArray *array) {
  uint32_t count = array->header.length;
  if (count == 0) {
    return 0;
  }
  void **block = nts_storage_alloc((size_t)count * sizeof(void *));
  if (block == 0) {
    fprintf(stderr, "nts: out of memory\n");
    abort();
  }
  NtsString *const *items = NTS_ITEMS(array, NtsString *);
  for (uint32_t at = 0; at < count; at++) {
    block[at] = nts_string_to_hstring(items[at]);
  }
  return block;
}

void nts_hstrings_release(const NtsArray *array, void *block) {
  void **handles = block;
  NtsString *const *items = NTS_ITEMS(array, NtsString *);
  for (uint32_t at = 0; handles != 0 && at < array->header.length; at++) {
    nts_hstring_release(items[at], handles[at]);
  }
  nts_storage_free(block);
}

/* An HSTRING a WinRT method returned, as a `string`: copied, and the HSTRING
 * deleted, since the caller owned it. NULL is the empty string. */
NtsString *nts_string_copy_hstring(void *h) {
  UINT32 length = 0;
  const wchar_t *units = WindowsGetStringRawBuffer((HSTRING)h, &length);
  return nts_str_alloc((const uint16_t *)units, length);
}

NtsString *nts_string_from_hstring(void *h) {
  UINT32 length = 0;
  const wchar_t *units = WindowsGetStringRawBuffer((HSTRING)h, &length);
  NtsString *made = nts_str_alloc((const uint16_t *)units, length);
  WindowsDeleteString((HSTRING)h);
  return made;
}

/* The object a WinRT method wrote to its result slot -- a pointer to the
 * interface pointer, `void *` so that every interface's converts -- which the
 * caller now owns: the call through which the compiler reads a COM result, so
 * that the ownership pass sees a +1 value produced by a call and releases it.
 */
void *nts_com_take(void *slot) { return *(void **)slot; }

/* `IUnknown::AddRef` and `Release`, which are slots 1 and 2 of every COM
 * object's table and not symbols. NULL is left alone. */
typedef struct {
  HRESULT(STDMETHODCALLTYPE *query_interface)(void *, const IID *, void **);
  ULONG(STDMETHODCALLTYPE *add_ref)(void *);
  ULONG(STDMETHODCALLTYPE *release)(void *);
} NtsUnknownTable;

void *nts_com_addref(void *object) {
  if (object != 0) {
    (*(const NtsUnknownTable **)object)->add_ref(object);
  }
  return object;
}

/* A COM object erased into a value -- `unknown`, a table's value, an array
 * of any -- holds one reference of the program's, counted as the program's
 * other references to it are. */
static void nts_com_value_retain(void *object) { nts_com_addref(object); }

static void nts_com_value_release(void *object);

__attribute__((constructor)) static void nts_com_register_family(void) {
  nts_handle_family_register(NTS_TAG_HANDLE_COM, nts_com_value_retain,
                             nts_com_value_release, "COM");
}

static uint32_t releases;

/* `IUnknown::Release`, uncounted: the runtime's own references. */
static void nts_unknown_release(void *object) {
  (*(const NtsUnknownTable **)object)->release(object);
}

/* The program's releases, which the counting provider emits: counted, so a
 * test can see the provider give back what it took. */
void nts_com_unlend(const void *object) { (void)object; }

void nts_com_release(void *object) {
  if (object != 0) {
    releases++;
    nts_unknown_release(object);
  }
}

static void nts_com_value_release(void *object) { nts_com_release(object); }

/* How many references the program has given back: a test's view of whether
 * the counting provider releases what it took. */
uint32_t nts_com_releases(void) { return releases; }

/* The Windows Runtime on this thread, once: single-threaded, the apartment a
 * thread with a message loop is, and the one XAML requires. A thread already
 * initialized otherwise keeps what it has. */
static void nts_winrt_initialize(void) {
  static int initialized;
  if (initialized) {
    return;
  }
  initialized = 1;
  HRESULT hr = RoInitialize(RO_INIT_SINGLETHREADED);
  if (FAILED(hr) && hr != RPC_E_CHANGED_MODE) {
    fprintf(stderr, "nts: RoInitialize failed (0x%08lx)\n", (unsigned long)hr);
    abort();
  }
}

/* An IID from the two words the compiler passes: its sixteen bytes as they
 * lie in memory, low word first. The compiler knows every IID a program
 * names, so none is parsed here -- a parse from text cost 440 ns a call,
 * measured, against 12.5 ns for the `QueryInterface` it served. */
static IID nts_iid(uint64_t low, uint64_t high) {
  IID iid;
  memcpy(&iid, &low, sizeof low);
  memcpy((unsigned char *)&iid + sizeof low, &high, sizeof high);
  return iid;
}

/* `iid` as `5F6B544A-2F53-48E1-91A3-F78B50A6345C`, for a message. */
static void nts_print_iid(FILE *to, const IID *iid) {
  fprintf(to, "%08lX-%04X-%04X-%02X%02X-%02X%02X%02X%02X%02X%02X",
          (unsigned long)iid->Data1, iid->Data2, iid->Data3, iid->Data4[0],
          iid->Data4[1], iid->Data4[2], iid->Data4[3], iid->Data4[4],
          iid->Data4[5], iid->Data4[6], iid->Data4[7]);
}

/* A delegate object: the layout the adapter reads (`NtsComDelegate`), then
 * this object's own table -- `Invoke` differs by signature, so the table is
 * per object rather than per type -- its count, and the interface it is.
 *
 * Agile, as C++/WinRT's delegates are: `QueryInterface` answers
 * `IAgileObject`, so a source calls it on whatever thread it completes on
 * rather than marshalling to this one -- which in a single-threaded
 * apartment would wait on a message loop to pump. The closure is still the
 * owning thread's: an `Invoke` there calls it, and one anywhere else is
 * carried there (`nts_com_carry`), as the last `Release` is. */
typedef struct {
  NtsComDelegate head;
  const void *slots[4];
  volatile LONG count;
  IID iid;
} NtsDelegateObject;

static uint32_t delegates;

/* {00000000-0000-0000-C000-000000000046}, spelled here so that no `uuid`
 * library is linked for one constant. */
static const IID nts_iid_unknown = {
    0x00000000, 0x0000, 0x0000, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}};

/* The delegate's end, on the thread owning its closure. */
static void nts_delegate_free(void *self) {
  NtsDelegateObject *delegate = self;
  nts_closure_unlend(delegate->head.context);
  delegates--;
  nts_storage_free(delegate);
}

static ULONG STDMETHODCALLTYPE nts_delegate_add_ref(void *self) {
  return (ULONG)InterlockedIncrement(&((NtsDelegateObject *)self)->count);
}

static ULONG STDMETHODCALLTYPE nts_delegate_release(void *self) {
  NtsDelegateObject *delegate = self;
  LONG left = InterlockedDecrement(&delegate->count);
  if (left == 0) {
    if (nts_is_owner_thread()) {
      nts_delegate_free(delegate);
    } else {
      /* The closure's count is the owning thread's: its give-back is
       * carried there, and so is the object, which counts delegates. */
      nts_post_from_any_thread(
          (NtsTask){nts_delegate_free, nts_delegate_free, delegate});
    }
  }
  return (ULONG)left;
}

static HRESULT STDMETHODCALLTYPE nts_delegate_query(void *self, const IID *iid,
                                                    void **out) {
  NtsDelegateObject *delegate = self;
  /* {94EA2B94-E9CC-49E0-C0FF-EE64CA8F5B90}: callable on any thread. */
  static const IID agile = {0x94EA2B94,
                            0xE9CC,
                            0x49E0,
                            {0xC0, 0xFF, 0xEE, 0x64, 0xCA, 0x8F, 0x5B, 0x90}};
  if (IsEqualGUID(iid, &nts_iid_unknown) || IsEqualGUID(iid, &agile) ||
      IsEqualGUID(iid, &delegate->iid)) {
    nts_delegate_add_ref(self);
    *out = self;
    return S_OK;
  }
  *out = 0;
  return E_NOINTERFACE;
}

/* One carried `Invoke`: the delegate and the arguments' copy, with the
 * offsets of the objects in it, which the carry holds a count of. */
typedef struct {
  void *delegate;
  void (*run)(void *delegate, void *arguments);
  const uint32_t *objects;
  uint32_t count;
  unsigned char arguments[];
} NtsCarried;

static void nts_carried_give_back(void *state) {
  NtsCarried *carried = state;
  for (uint32_t at = 0; at < carried->count; at++) {
    nts_com_release(*(void **)(carried->arguments + carried->objects[at]));
  }
  nts_com_release(carried->delegate);
  nts_storage_free(carried);
}

/* The give-back follows the call and is not skipped by it: a handler that
 * throws does not unwind through here, since the bridge ends the process at
 * the boundary, naming it (windows-winrt's `throw` arm). */
static void nts_carried_run(void *state) {
  NtsCarried *carried = state;
  carried->run(carried->delegate, carried->arguments);
  nts_carried_give_back(state);
}

void nts_com_carry(void *delegate, const void *arguments, size_t size,
                   const uint32_t *objects, uint32_t count,
                   void (*run)(void *delegate, void *arguments)) {
  /* Made on the calling thread and freed on the owner's, after the call. */
  NtsCarried *carried = nts_storage_runtime_alloc(sizeof *carried + size);
  if (carried == 0) {
    fprintf(stderr, "nts: out of memory carrying a delegate's call\n");
    abort();
  }
  carried->delegate = delegate;
  carried->run = run;
  carried->objects = objects;
  carried->count = count;
  memcpy(carried->arguments, arguments, size);
  nts_com_addref(delegate);
  for (uint32_t at = 0; at < count; at++) {
    nts_com_addref(*(void **)(carried->arguments + objects[at]));
  }
  nts_post_from_any_thread(
      (NtsTask){nts_carried_run, nts_carried_give_back, carried});
}

void *nts_com_delegate(void *invoke, void *bridge, void *context,
                       uint64_t iid_low, uint64_t iid_high) {
  NtsDelegateObject *delegate = nts_storage_runtime_alloc(sizeof *delegate);
  if (delegate == 0) {
    fprintf(stderr, "nts: out of memory making a delegate\n");
    abort();
  }
  delegate->iid = nts_iid(iid_low, iid_high);
  delegate->slots[0] = (const void *)nts_delegate_query;
  delegate->slots[1] = (const void *)nts_delegate_add_ref;
  delegate->slots[2] = (const void *)nts_delegate_release;
  delegate->slots[3] = invoke;
  delegate->head.table = delegate->slots;
  delegate->head.bridge = bridge;
  delegate->head.context = context;
  delegate->count = 1;
  delegates++;
  return delegate;
}

uint32_t nts_com_delegates(void) { return delegates; }

/* `object` as the interface `iid` names, by `QueryInterface`: a reference of
 * its own, which the caller releases. An object without the interface ends
 * the process naming it -- the binding said its class implements it, and a
 * wrong table is not something to call through. */
static void *nts_query(void *object, const IID *iid) {
  void *answer = 0;
  HRESULT hr = (*(const NtsUnknownTable **)object)
                   ->query_interface(object, iid, &answer);
  if (FAILED(hr) || answer == 0) {
    fprintf(stderr, "nts: the object does not implement the interface ");
    nts_print_iid(stderr, iid);
    fprintf(stderr, " (0x%08lx)\n", (unsigned long)hr);
    abort();
  }
  return answer;
}

void *nts_com_query(void *object, uint64_t iid_low, uint64_t iid_high) {
  IID wanted = nts_iid(iid_low, iid_high);
  return nts_query(object, &wanted);
}

void *nts_com_query_array(const NtsArray *array, uint64_t iid_low,
                          uint64_t iid_high) {
  uint32_t count = array->header.length;
  if (count == 0) {
    return 0;
  }
  void **block = nts_storage_alloc((size_t)count * sizeof(void *));
  if (block == 0) {
    fprintf(stderr, "nts: out of memory\n");
    abort();
  }
  IID wanted = nts_iid(iid_low, iid_high);
  void *const *items = NTS_ITEMS(array, void *);
  for (uint32_t at = 0; at < count; at++) {
    block[at] = items[at] == 0 ? 0 : nts_query(items[at], &wanted);
  }
  return block;
}

void nts_com_release_array(const NtsArray *array, void *block) {
  void **items = block;
  for (uint32_t at = 0; items != 0 && at < array->header.length; at++) {
    if (items[at] != 0) {
      nts_unknown_release(items[at]);
    }
  }
  nts_storage_free(block);
}

/* `Windows.Foundation.PropertyValue`'s statics, activated once: what boxes a
 * string, a number or a boolean for a slot taking an object. */
static const IID nts_iid_property_value_statics = {
    0x629BDBC8,
    0xD932,
    0x4FF4,
    {0x96, 0xB9, 0x8D, 0x96, 0xC5, 0xC1, 0xE8, 0x58}};

static void *nts_property_value_statics(void) {
  static void *statics;
  if (statics == 0) {
    static const wchar_t name[] = L"Windows.Foundation.PropertyValue";
    HSTRING_HEADER header;
    HSTRING handle;
    HRESULT hr = WindowsCreateStringReference(
        name, (UINT32)(sizeof name / sizeof *name - 1), &header, &handle);
    if (SUCCEEDED(hr)) {
      hr = RoGetActivationFactory(handle, &nts_iid_property_value_statics,
                                  &statics);
    }
    if (FAILED(hr)) {
      fprintf(stderr,
              "nts: Windows.Foundation.PropertyValue is not activatable "
              "(0x%08lx)\n",
              (unsigned long)hr);
      abort();
    }
  }
  return statics;
}

/* The numeric arrays an `IPropertyValue` holds, one row each: its
 * `PropertyType`, the slot of `IPropertyValue`'s getter for it -- which is
 * also the slot of `IPropertyValueStatics`' `Create` for it -- and the typed
 * array's element kind. `Int64Array` and `UInt64Array` have no typed array
 * (they are `bigint`), and the rest are not numbers. */
typedef struct {
  int32_t type;
  unsigned slot;
  uint8_t kind;
} NtsPropertyArray;

static const NtsPropertyArray nts_property_arrays[] = {
    {1025, 26, NTS_ELEMENT_U8},  {1026, 27, NTS_ELEMENT_I16},
    {1027, 28, NTS_ELEMENT_U16}, {1028, 29, NTS_ELEMENT_I32},
    {1029, 30, NTS_ELEMENT_U32}, {1032, 33, NTS_ELEMENT_F32},
    {1033, 34, NTS_ELEMENT_F64},
};

/* The row for an `IPropertyValue` of `type`, which unboxing reads. */
static const NtsPropertyArray *nts_property_array_of_type(int32_t type) {
  for (size_t at = 0;
       at < sizeof nts_property_arrays / sizeof *nts_property_arrays; at++) {
    if (nts_property_arrays[at].type == type) {
      return &nts_property_arrays[at];
    }
  }
  return 0;
}

/* The row for a typed array of element `kind`, which boxing reads. */
static const NtsPropertyArray *nts_property_array_of_kind(uint8_t kind) {
  for (size_t at = 0;
       at < sizeof nts_property_arrays / sizeof *nts_property_arrays; at++) {
    if (nts_property_arrays[at].kind == kind) {
      return &nts_property_arrays[at];
    }
  }
  return 0;
}

void *nts_winrt_box(NtsValue value) {
  void *boxed = 0;
  HRESULT hr = S_OK;
  switch (value.tag) {
  case NTS_TAG_UNDEFINED:
  case NTS_TAG_NULL:
    return 0;
  case NTS_TAG_HANDLE_COM:
    return nts_com_addref(nts_value_native(value));
  case NTS_TAG_STRING: {
    const NtsString *s = (const NtsString *)nts_value_reference(value);
    void *text = nts_string_to_hstring(s);
    void *statics = nts_property_value_statics();
    hr = ((HRESULT(STDMETHODCALLTYPE *)(void *, void *, void **))(
        *(void ***)statics)[18])(statics, text, &boxed);
    nts_hstring_release(s, text);
    break;
  }
  case NTS_TAG_NUMBER: {
    void *statics = nts_property_value_statics();
    hr = ((HRESULT(STDMETHODCALLTYPE *)(void *, double, void **))(
        *(void ***)statics)[15])(statics, nts_value_number(value), &boxed);
    break;
  }
  case NTS_TAG_BOOLEAN: {
    void *statics = nts_property_value_statics();
    hr = ((HRESULT(STDMETHODCALLTYPE *)(void *, uint8_t, void **))(
        *(void ***)statics)[17])(statics, (uint8_t)nts_value_boolean(value),
                                 &boxed);
    break;
  }
  /* A typed array, as the JavaScript projection boxed one: an
   * `IPropertyValue` of the array, whose elements Windows copies -- and an
   * array of strings the same way, each lent as an `HSTRING` for the call. */
  case NTS_TAG_OBJECT: {
    if (nts_is_array(value)) {
      const NtsArray *array = (const NtsArray *)nts_value_reference(value);
      NtsHeader *const *items = NTS_ITEMS(array, NtsHeader *);
      for (uint32_t at = 0; at < array->header.length; at++) {
        if (items[at] == 0 || items[at]->descriptor->kind != NTS_KIND_STRING) {
          fprintf(stderr, "nts: an array where the Windows Runtime takes an "
                          "object, which is boxed only when it holds "
                          "strings\n");
          abort();
        }
      }
      void *statics = nts_property_value_statics();
      void *block = nts_strings_to_hstrings(array);
      hr = ((HRESULT(STDMETHODCALLTYPE *)(void *, uint32_t, void *, void **))(*(
          void ***)statics)[37])(statics, array->header.length, block, &boxed);
      nts_hstrings_release(array, block);
      break;
    }
    const NtsView *view = nts_value_is_view(value)
                              ? (const NtsView *)nts_value_reference(value)
                              : 0;
    const NtsPropertyArray *row =
        view ? nts_property_array_of_kind(view->kind) : 0;
    if (row == 0) {
      fprintf(stderr, "nts: an object where the Windows Runtime takes one, "
                      "which is not a Windows Runtime object or a typed array "
                      "of a kind it holds\n");
      abort();
    }
    void *statics = nts_property_value_statics();
    hr = ((
        HRESULT(STDMETHODCALLTYPE *)(void *, uint32_t, const void *, void **))(
        *(void ***)statics)[row->slot])(
        statics, (uint32_t)nts_view_length(view), nts_view_bytes(view), &boxed);
    break;
  }
  default:
    fprintf(stderr,
            "nts: a value tagged %u where the Windows Runtime takes an "
            "object, which only a string, number, boolean or object is\n",
            (unsigned)value.tag);
    abort();
  }
  if (FAILED(hr)) {
    fprintf(stderr,
            "nts: boxing a value for the Windows Runtime failed "
            "(0x%08lx)\n",
            (unsigned long)hr);
    abort();
  }
  return boxed;
}

/* An `IReference<T>` of the runtime's own, for a `T` `PropertyValue` makes no
 * box of -- an enum, `Color`, a vector: `IReference<T>` of the instantiation
 * it was made for, `IInspectable`, and agile, holding `size` bytes of `T`
 * that `get_Value` copies out. */
typedef struct NtsReference {
  const void *const *table;
  volatile LONG count;
  IID iid;
  uint32_t size;
  _Alignas(8) unsigned char value[];
} NtsReference;

static HRESULT STDMETHODCALLTYPE nts_reference_query(void *self,
                                                     const IID *wanted,
                                                     void **out) {
  /* `IUnknown`, `IInspectable` and `IAgileObject`, beside its own. */
  static const IID unknown = {
      0x00000000, 0x0000, 0x0000, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}};
  static const IID inspectable = {
      0xAF86E2E0,
      0xB12D,
      0x4C6A,
      {0x9C, 0x5A, 0xD7, 0xAA, 0x65, 0x10, 0x1E, 0x90}};
  static const IID agile = {0x94EA2B94,
                            0xE9CC,
                            0x49E0,
                            {0xC0, 0xFF, 0xEE, 0x64, 0xCA, 0x8F, 0x5B, 0x90}};
  NtsReference *reference = self;
  if (IsEqualIID(wanted, &unknown) || IsEqualIID(wanted, &inspectable) ||
      IsEqualIID(wanted, &agile) || IsEqualIID(wanted, &reference->iid)) {
    InterlockedIncrement(&reference->count);
    *out = self;
    return S_OK;
  }
  *out = 0;
  return E_NOINTERFACE;
}

static ULONG STDMETHODCALLTYPE nts_reference_add_ref(void *self) {
  return (ULONG)InterlockedIncrement(&((NtsReference *)self)->count);
}

static ULONG STDMETHODCALLTYPE nts_reference_release(void *self) {
  LONG left = InterlockedDecrement(&((NtsReference *)self)->count);
  if (left == 0) {
    nts_storage_free(self);
  }
  return (ULONG)left;
}

static HRESULT STDMETHODCALLTYPE nts_reference_iids(void *self, ULONG *count,
                                                    IID **iids) {
  IID *one = CoTaskMemAlloc(sizeof(IID));
  if (one == 0) {
    return E_OUTOFMEMORY;
  }
  *one = ((NtsReference *)self)->iid;
  *count = 1;
  *iids = one;
  return S_OK;
}

static HRESULT STDMETHODCALLTYPE nts_reference_class_name(void *self,
                                                          void **name) {
  (void)self;
  *name = 0;
  return S_OK;
}

static HRESULT STDMETHODCALLTYPE nts_reference_trust(void *self,
                                                     int32_t *level) {
  (void)self;
  *level = 0; /* BaseTrust */
  return S_OK;
}

static HRESULT STDMETHODCALLTYPE nts_reference_value(void *self, void *out) {
  const NtsReference *reference = self;
  memcpy(out, reference->value, reference->size);
  return S_OK;
}

static const void *const nts_reference_table[] = {
    (const void *)nts_reference_query,      (const void *)nts_reference_add_ref,
    (const void *)nts_reference_release,    (const void *)nts_reference_iids,
    (const void *)nts_reference_class_name, (const void *)nts_reference_trust,
    (const void *)nts_reference_value};

void *nts_winrt_reference(const void *value, double size, int32_t type,
                          uint64_t iid_low, uint64_t iid_high) {
  IID iid = nts_iid(iid_low, iid_high);
  void *statics = nts_property_value_statics();
  void *boxed = 0;
  HRESULT hr = S_OK;
  /* A `PropertyType` `PropertyValue` makes a box of, whose `Create…` is
   * slot 6 + type for `UInt8` (1) to `String` (12), then `Guid` (16) at 20
   * and `DateTime` (14) to `Rect` (19) at 21 to 25. */
  typedef struct {
    float a, b;
  } Pair;
  typedef struct {
    float x, y, width, height;
  } Rectangle;
  switch (type) {
  case 1:
  case 11:
    hr = ((HRESULT(STDMETHODCALLTYPE *)(void *, uint8_t, void **))(*(
        void ***)statics)[6 + type])(statics, *(const uint8_t *)value, &boxed);
    break;
  case 2:
  case 3:
  case 10:
    hr = ((HRESULT(STDMETHODCALLTYPE *)(void *, uint16_t, void **))(*(
        void ***)statics)[6 + type])(statics, *(const uint16_t *)value, &boxed);
    break;
  case 4:
  case 5:
    hr = ((HRESULT(STDMETHODCALLTYPE *)(void *, uint32_t, void **))(*(
        void ***)statics)[6 + type])(statics, *(const uint32_t *)value, &boxed);
    break;
  case 6:
  case 7:
    hr = ((HRESULT(STDMETHODCALLTYPE *)(void *, uint64_t, void **))(*(
        void ***)statics)[6 + type])(statics, *(const uint64_t *)value, &boxed);
    break;
  case 8:
    hr = ((HRESULT(STDMETHODCALLTYPE *)(void *, float, void **))(
        *(void ***)statics)[14])(statics, *(const float *)value, &boxed);
    break;
  case 9:
    hr = ((HRESULT(STDMETHODCALLTYPE *)(void *, double, void **))(
        *(void ***)statics)[15])(statics, *(const double *)value, &boxed);
    break;
  case 14:
  case 15:
    hr = ((HRESULT(STDMETHODCALLTYPE *)(void *, int64_t, void **))(*(
        void ***)statics)[7 + type])(statics, *(const int64_t *)value, &boxed);
    break;
  case 17:
  case 18:
    hr = ((HRESULT(STDMETHODCALLTYPE *)(void *, Pair, void **))(
        *(void ***)statics)[6 + type])(statics, *(const Pair *)value, &boxed);
    break;
  case 19:
    hr = ((HRESULT(STDMETHODCALLTYPE *)(void *, Rectangle, void **))(
        *(void ***)statics)[25])(statics, *(const Rectangle *)value, &boxed);
    break;
  default: {
    size_t bytes = size > 0 ? (size_t)size : 0;
    NtsReference *reference =
        nts_storage_runtime_alloc(sizeof(NtsReference) + bytes);
    if (reference == 0) {
      fprintf(stderr, "nts: out of memory\n");
      abort();
    }
    reference->table = nts_reference_table;
    reference->count = 1;
    reference->iid = iid;
    reference->size = (uint32_t)bytes;
    memcpy(reference->value, value, bytes);
    return reference;
  }
  }
  void *wanted = 0;
  if (SUCCEEDED(hr)) {
    hr = (*(const NtsUnknownTable **)boxed)
             ->query_interface(boxed, &iid, &wanted);
    nts_unknown_release(boxed);
  }
  if (FAILED(hr)) {
    fprintf(stderr,
            "nts: making an IReference for the Windows Runtime failed "
            "(0x%08lx)\n",
            (unsigned long)hr);
    abort();
  }
  return wanted;
}

/* {4BD682DD-7554-40E9-9A9B-82654EDE7E62}: `IPropertyValue`, which a boxed
 * primitive answers. Its slots from 6: `get_Type`, `get_IsNumericScalar`,
 * then one getter per `PropertyType`, `GetUInt8` at 8 through `GetString` at
 * 19. */
static const IID nts_iid_property_value = {
    0x4BD682DD,
    0x7554,
    0x40E9,
    {0x9A, 0x9B, 0x82, 0x65, 0x4E, 0xDE, 0x7E, 0x62}};

typedef HRESULT(STDMETHODCALLTYPE *NtsPropertyGetter)(void *, void *);

/* A number an `IPropertyValue` of `type` holds, read through its getter. */
static int nts_property_number(void *boxed, int32_t type, double *out) {
  union {
    uint8_t u8;
    int16_t i16;
    uint16_t u16;
    int32_t i32;
    uint32_t u32;
    int64_t i64;
    uint64_t u64;
    float f32;
    double f64;
  } read = {0};
  /* `PropertyType` 1..9 is `UInt8` .. `Double`, whose getters are slots
   * 8..16 in the same order. */
  if (type < 1 || type > 9) {
    return 0;
  }
  NtsPropertyGetter getter =
      (NtsPropertyGetter)(*(void ***)boxed)[8 + (type - 1)];
  if (FAILED(getter(boxed, &read))) {
    return 0;
  }
  switch (type) {
  case 1:
    *out = read.u8;
    break;
  case 2:
    *out = read.i16;
    break;
  case 3:
    *out = read.u16;
    break;
  case 4:
    *out = read.i32;
    break;
  case 5:
    *out = read.u32;
    break;
  case 6:
    *out = (double)read.i64;
    break;
  case 7:
    *out = (double)read.u64;
    break;
  case 8:
    *out = read.f32;
    break;
  default:
    *out = read.f64;
    break;
  }
  return 1;
}

NtsValue nts_winrt_unbox(void *object) {
  if (object == 0) {
    return nts_value_of_null();
  }
  void *boxed = 0;
  if (FAILED((*(const NtsUnknownTable **)object)
                 ->query_interface(object, &nts_iid_property_value, &boxed)) ||
      boxed == 0) {
    return nts_value_of_handle(object, NTS_TAG_HANDLE_COM);
  }
  int32_t type = 0;
  NtsValue value = nts_value_of_null();
  int read =
      SUCCEEDED(((NtsPropertyGetter)(*(void ***)boxed)[6])(boxed, &type));
  double number;
  if (read && type == 12) { /* String */
    void *text = 0;
    read = SUCCEEDED(((NtsPropertyGetter)(*(void ***)boxed)[19])(boxed, &text));
    if (read) {
      value = nts_value_of_reference((NtsHeader *)nts_string_from_hstring(text),
                                     NTS_TAG_STRING);
    }
  } else if (read && type == 11) { /* Boolean */
    uint8_t flag = 0;
    read = SUCCEEDED(((NtsPropertyGetter)(*(void ***)boxed)[18])(boxed, &flag));
    value = nts_value_of_boolean(flag != 0);
  } else if (read && nts_property_number(boxed, type, &number)) {
    value = nts_value_of_number(number);
  } else if (read && type == 1036) { /* StringArray */
    uint32_t count = 0;
    void *handles = 0;
    read =
        SUCCEEDED(((HRESULT(STDMETHODCALLTYPE *)(void *, uint32_t *, void **))(
            *(void ***)boxed)[37])(boxed, &count, &handles));
    if (read) {
      NtsArray *strings = nts_winrt_received_strings(handles, count);
      value = nts_value_of_reference((NtsHeader *)strings, NTS_TAG_OBJECT);
    }
  } else if (read && nts_property_array_of_type(type)) {
    /* A numeric array, unboxed as the JavaScript projection unboxed one:
     * a typed array of the program's, copied, the block freed. */
    const NtsPropertyArray *row = nts_property_array_of_type(type);
    uint32_t count = 0;
    void *elements = 0;
    read =
        SUCCEEDED(((HRESULT(STDMETHODCALLTYPE *)(void *, uint32_t *, void **))(
            *(void ***)boxed)[row->slot])(boxed, &count, &elements));
    if (read) {
      NtsView *view = nts_winrt_received(elements, count, (double)row->kind);
      value = nts_value_of_reference((NtsHeader *)view, NTS_TAG_OBJECT);
    }
  } else {
    read = 0;
  }
  nts_unknown_release(boxed);
  if (!read) {
    /* A boxed value of a type the program has no primitive for -- a
     * `DateTime`, an array of objects -- is the object. */
    return nts_value_of_handle(object, NTS_TAG_HANDLE_COM);
  }
  nts_com_release(object);
  return value;
}

bool nts_winrt_is(NtsValue value, uint64_t iid_low, uint64_t iid_high) {
  if (value.tag != NTS_TAG_HANDLE_COM || nts_value_native(value) == NULL) {
    return false;
  }
  IID wanted = nts_iid(iid_low, iid_high);
  void *answer = 0;
  void *object = nts_value_native(value);
  if (FAILED((*(const NtsUnknownTable **)object)
                 ->query_interface(object, &wanted, &answer)) ||
      answer == 0) {
    return false;
  }
  nts_unknown_release(answer);
  return true;
}

/* Events, as `addEventListener` registers them: an object's event and a
 * function, and the token the event's `add_` answered, which its `remove_`
 * takes back. Keyed as the DOM keys a listener -- the object by its
 * `IUnknown`, the one pointer every interface of it answers; the event by its
 * interface and `add_` slot; the function by its closure, the delegate's
 * context -- so a function added twice is registered once, and removing one
 * that was never added does nothing.
 *
 * Neither the object nor the function is counted: the source keeps each
 * delegate, and the delegate its closure, for as long as the listener is
 * added. An entry keeps a weak reference to its object instead, so that
 * one whose object has ended is known for what it is -- a new object at the
 * same address would otherwise find its own listener registered already --
 * and dropped where it is found. An object with no weak reference (no
 * `IWeakReferenceSource`) is keyed by its address alone. */
typedef struct NtsListening {
  void *object;
  void *weak;
  IID iid;
  uint32_t add;
  void *listener;
  int64_t token;
  struct NtsListening *next;
} NtsListening;

/* A table of lists by key, a power of two long, grown at one entry a list. */
static NtsListening **listenings;
static size_t listening_buckets;
static size_t listening_count;

/* {00000038-0000-0000-C000-000000000046}: `IWeakReferenceSource`, whose
 * `GetWeakReference` answers the `IWeakReference` an entry keeps. */
static const IID nts_iid_weak_source = {
    0x00000038, 0x0000, 0x0000, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}};

static size_t nts_listening_bucket(const void *object, const void *listener,
                                   uint32_t add) {
  uint64_t key = (uint64_t)(uintptr_t)object * 0x9E3779B97F4A7C15ull ^
                 (uint64_t)(uintptr_t)listener * 0xC2B2AE3D27D4EB4Full ^ add;
  key ^= key >> 29;
  return (size_t)key & (listening_buckets - 1);
}

/* A weak reference to `identity`, or NULL for an object that gives none. */
static void *nts_weak_of(void *identity) {
  void *source = 0;
  if (FAILED((*(const NtsUnknownTable **)identity)
                 ->query_interface(identity, &nts_iid_weak_source, &source)) ||
      source == 0) {
    return 0;
  }
  void *weak = 0;
  HRESULT hr = ((HRESULT(STDMETHODCALLTYPE *)(void *, void **))(
      *(void ***)source)[3])(source, &weak);
  nts_unknown_release(source);
  return SUCCEEDED(hr) ? weak : 0;
}

/* Whether the object an entry was made for is still the one alive. */
static int nts_listening_alive(const NtsListening *entry) {
  if (entry->weak == 0) {
    return 1;
  }
  void *resolved = 0;
  HRESULT hr = ((HRESULT(STDMETHODCALLTYPE *)(void *, const IID *, void **))(
      *(void ***)entry->weak)[3])(entry->weak, &nts_iid_unknown, &resolved);
  if (FAILED(hr) || resolved == 0) {
    return 0;
  }
  nts_unknown_release(resolved);
  return 1;
}

static void nts_listening_free(NtsListening *entry) {
  if (entry->weak != 0) {
    nts_unknown_release(entry->weak);
  }
  nts_storage_free(entry);
  listening_count--;
}

/* The link holding the entry for this object, event and function, or the
 * list's end: an entry whose object has ended is dropped on the way. */
static NtsListening **nts_listening(void *object, const IID *iid, uint32_t add,
                                    void *listener) {
  if (listening_buckets == 0) {
    return 0;
  }
  NtsListening **link =
      &listenings[nts_listening_bucket(object, listener, add)];
  while (*link != 0) {
    NtsListening *entry = *link;
    if (entry->object == object && entry->listener == listener &&
        entry->add == add && memcmp(&entry->iid, iid, sizeof *iid) == 0) {
      if (nts_listening_alive(entry)) {
        return link;
      }
      *link = entry->next;
      nts_listening_free(entry);
      continue;
    }
    link = &entry->next;
  }
  return link;
}

static void nts_listening_grow(void) {
  size_t buckets = listening_buckets == 0 ? 16 : listening_buckets * 2;
  NtsListening **grown = nts_storage_runtime_zeroed(buckets, sizeof *grown);
  if (grown == 0) {
    fprintf(stderr, "nts: out of memory adding an event listener\n");
    abort();
  }
  NtsListening **old = listenings;
  size_t old_buckets = listening_buckets;
  listenings = grown;
  listening_buckets = buckets;
  for (size_t at = 0; at < old_buckets; at++) {
    for (NtsListening *entry = old[at], *next; entry != 0; entry = next) {
      next = entry->next;
      NtsListening **head = &listenings[nts_listening_bucket(
          entry->object, entry->listener, entry->add)];
      entry->next = *head;
      *head = entry;
    }
  }
  nts_storage_free(old);
}

int32_t nts_winrt_listen(void *object, uint64_t iid_low, uint64_t iid_high,
                         uint32_t add, void *delegate) {
  IID iid = nts_iid(iid_low, iid_high);
  void *identity = nts_query(object, &nts_iid_unknown);
  void *listener = ((NtsComDelegate *)delegate)->context;
  if (listening_count >= listening_buckets) {
    nts_listening_grow();
  }
  NtsListening **link = nts_listening(identity, &iid, add, listener);
  HRESULT hr = S_OK;
  if (*link == 0) {
    void *face = nts_query(object, &iid);
    int64_t token = 0;
    hr = ((HRESULT(STDMETHODCALLTYPE *)(void *, void *, int64_t *))(
        *(void ***)face)[add])(face, delegate, &token);
    nts_unknown_release(face);
    if (SUCCEEDED(hr)) {
      NtsListening *entry = nts_storage_runtime_alloc(sizeof *entry);
      if (entry == 0) {
        fprintf(stderr, "nts: out of memory adding an event listener\n");
        abort();
      }
      *entry = (NtsListening){
          identity, nts_weak_of(identity), iid, add, listener, token, 0};
      *link = entry;
      listening_count++;
    }
  }
  nts_unknown_release(identity);
  return hr;
}

int32_t nts_winrt_unlisten(void *object, uint64_t iid_low, uint64_t iid_high,
                           uint32_t add, uint32_t remove, void *listener) {
  IID iid = nts_iid(iid_low, iid_high);
  void *identity = nts_query(object, &nts_iid_unknown);
  NtsListening **link = nts_listening(identity, &iid, add, listener);
  nts_unknown_release(identity);
  if (link == 0 || *link == 0) {
    return S_OK;
  }
  NtsListening *entry = *link;
  *link = entry->next;
  int64_t token = entry->token;
  nts_listening_free(entry);
  void *face = nts_query(object, &iid);
  HRESULT hr = ((HRESULT(STDMETHODCALLTYPE *)(void *, int64_t))(
      *(void ***)face)[remove])(face, token);
  nts_unknown_release(face);
  return hr;
}

/* One activated factory: its class's name as UTF-16, which the cache owns,
 * the interface it was asked as, and the object. */
typedef struct NtsFactory {
  uint16_t *name;
  uint32_t length;
  IID iid;
  void *factory;
  struct NtsFactory *next;
} NtsFactory;

static uint32_t activations;

/* How many factories have been activated, for a test that the cache below
 * hits: a cache that never hits returns the right factory every time. */
uint32_t nts_winrt_activations(void) { return activations; }

/* Whether `s` is the class name `name`, compared in `s`'s own width: a
 * class name is ASCII and so stored one byte wide, and widening it to
 * compare was a `malloc` and a copy on every static call. */
static int nts_same_name(const NtsString *s, const uint16_t *name,
                         uint32_t length) {
  if (s->length != length) {
    return 0;
  }
  if (s->flags & NTS_TWO_BYTE) {
    return memcmp(NTS_ELEMENTS(s, uint16_t), name, (size_t)length * 2u) == 0;
  }
  const unsigned char *bytes = NTS_ELEMENTS(s, unsigned char);
  for (uint32_t at = 0; at < length; at++) {
    if (bytes[at] != name[at]) {
      return 0;
    }
  }
  return 1;
}

/* A runtime class's activation factory, as the interface `iid` names --
 * `IJsonValueStatics` for `Windows.Data.Json.JsonValue` -- activated once and
 * kept for the life of the process, as C++/WinRT's factory cache keeps it.
 * Borrowed: the caller neither adds a reference nor releases one.
 *
 * A class that cannot be activated ends the process naming it: the binding
 * said it exists, and there is no value to go on with. */
/* The Windows App SDK's release a program is bound against: 1.8, as
 * `MddBootstrapInitialize2` spells a major and minor version. The compiler's
 * `WINAPPSDK_VERSION` says the same, and a test holds the two together. */
#define NTS_WINAPPSDK_MAJOR_MINOR 0x00010008u

/* The Windows App SDK's runtime, found for this process once: an unpackaged
 * program asks the bootstrapper, which ships beside it, to add the installed
 * framework package to its package graph -- after which `Microsoft.*` classes
 * activate like any other. Loaded rather than linked, so a program that uses
 * no `Microsoft.*` class carries no dependency on it, and one that does and
 * lacks it is told which file is missing. */
static void nts_winappsdk_bootstrap(void) {
  static int bootstrapped;
  if (bootstrapped) {
    return;
  }
  bootstrapped = 1;
  HMODULE bootstrapper =
      LoadLibraryW(L"Microsoft.WindowsAppRuntime.Bootstrap.dll");
  if (bootstrapper == 0) {
    fprintf(stderr, "nts: Microsoft.WindowsAppRuntime.Bootstrap.dll is not "
                    "beside the program, which uses the Windows App SDK\n");
    abort();
  }
  typedef HRESULT(WINAPI * Initialize)(UINT32, PCWSTR, UINT64, int);
  Initialize initialize = (Initialize)(void (*)(void))GetProcAddress(
      bootstrapper, "MddBootstrapInitialize2");
  /* Any installed 1.8 runtime (minimum version 0), and no dialog offering to
   * install one: a program run unattended fails with the HRESULT instead. */
  HRESULT hr = initialize == 0
                   ? E_NOINTERFACE
                   : initialize(NTS_WINAPPSDK_MAJOR_MINOR, L"", 0, 0);
  if (FAILED(hr)) {
    fprintf(stderr,
            "nts: the Windows App SDK 1.8 runtime could not be found "
            "(0x%08lx); install it from "
            "https://aka.ms/windowsappsdk/1.8/latest/"
            "windowsappruntimeinstall-x64.exe\n",
            (unsigned long)hr);
    abort();
  }
}

static void *nts_factory(const NtsString *class_name, const IID *wanted) {
  static NtsFactory *factories;
  for (NtsFactory **link = &factories; *link != 0; link = &(*link)->next) {
    NtsFactory *known = *link;
    if (IsEqualGUID(&known->iid, wanted) &&
        nts_same_name(class_name, known->name, known->length)) {
      /* To the front: a program's loops call a few classes' statics. */
      *link = known->next;
      known->next = factories;
      factories = known;
      return known->factory;
    }
  }
  nts_winrt_initialize();
  NtsFactory *kept = nts_storage_runtime_alloc(sizeof *kept);
  uint16_t *name =
      nts_storage_runtime_alloc(((size_t)class_name->length + 1u) * 2u);
  if (kept == 0 || name == 0) {
    abort();
  }
  for (uint32_t at = 0; at < class_name->length; at++) {
    name[at] = (class_name->flags & NTS_TWO_BYTE)
                   ? NTS_ELEMENTS(class_name, uint16_t)[at]
                   : NTS_ELEMENTS(class_name, unsigned char)[at];
  }
  name[class_name->length] = 0;
  static const uint16_t microsoft[] = {'M', 'i', 'c', 'r', 'o',
                                       's', 'o', 'f', 't', '.'};
  if (class_name->length > 10 &&
      memcmp(name, microsoft, sizeof microsoft) == 0) {
    nts_winappsdk_bootstrap();
  }
  HSTRING_HEADER header;
  HSTRING reference = 0;
  void *factory = 0;
  HRESULT hr = WindowsCreateStringReference(
      (const wchar_t *)name, class_name->length, &header, &reference);
  if (SUCCEEDED(hr)) {
    hr = RoGetActivationFactory(reference, wanted, &factory);
  }
  if (FAILED(hr)) {
    fprintf(stderr,
            "nts: the Windows Runtime has no class the binding names "
            "(0x%08lx)\n",
            (unsigned long)hr);
    abort();
  }
  activations++;
  kept->name = name;
  kept->length = class_name->length;
  kept->iid = *wanted;
  kept->factory = factory;
  kept->next = factories;
  factories = kept;
  return factory;
}

void *nts_winrt_factory(const NtsString *class_name, uint64_t iid_low,
                        uint64_t iid_high) {
  NTS_NOT_REFUSED(class_name);
  IID wanted = nts_iid(iid_low, iid_high);
  return nts_factory(class_name, &wanted);
}

/* A runtime class made by its default constructor, as the interface `iid`
 * names: `IActivationFactory::ActivateInstance` (slot 6) on the class's cached
 * factory, then `QueryInterface` from the `IInspectable` that answers. A
 * reference the caller owns. */
void *nts_winrt_activate(const NtsString *class_name, uint64_t iid_low,
                         uint64_t iid_high) {
  NTS_NOT_REFUSED(class_name);
  /* `IActivationFactory`: {00000035-0000-0000-C000-000000000046}. */
  static const IID activation = {
      0x00000035, 0x0000, 0x0000, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}};
  void *factory = nts_factory(class_name, &activation);
  typedef HRESULT(STDMETHODCALLTYPE * Activate)(void *, void **);
  void *made = 0;
  HRESULT hr = ((Activate)(*(void ***)factory)[6])(factory, &made);
  if (FAILED(hr) || made == 0) {
    fprintf(stderr,
            "nts: the runtime class could not be constructed (0x%08lx)\n",
            (unsigned long)hr);
    abort();
  }
  IID wanted = nts_iid(iid_low, iid_high);
  void *answer = nts_query(made, &wanted);
  nts_unknown_release(made);
  return answer;
}

/* The outer object a class the program writes over a composable class is
 * (`nts_com_compose`): a face per interface it answers itself -- its
 * identity, WinUI's metadata provider where asked for, and one per
 * interface it overrides -- each a table and the way back to the object,
 * its count, and the base class's object it aggregates (`inner`, the
 * non-delegating `IInspectable`). Everything it does not answer is the
 * inner's. `instance` is the base's default interface on the aggregate: what
 * the program holds and `this` is, not held here, since its count is this
 * object's. Measured first as a C oracle on the VM
 * (~/.cache/nts/windows/oracles/winui-aggregation.c). */
typedef struct NtsComOuter NtsComOuter;
typedef struct {
  const void *const *table;
  NtsComOuter *outer;
  /* The inner's own implementation of this face's interface, which a slot
   * the class does not override forwards to: found on the first forward. */
  void *volatile base;
} NtsComFace;
struct NtsComOuter {
  volatile LONG count;
  void *inner;
  void *instance;
  void *provider;
  /* The object holding the class's fields, made with the instance and given
   * back with it; null for a class without. */
  void *state;
  NtsComClass *cls;
  NtsComFace identity;
  NtsComFace metadata;
  NtsComFace faces[];
};

static NtsComOuter *nts_com_outer_of(void *face) {
  return ((NtsComFace *)face)->outer;
}

void *nts_com_outer_instance(void *face) {
  return nts_com_outer_of(face)->instance;
}

void *nts_com_outer_base(void *face) {
  NtsComFace *at = face;
  if (at->base != 0) {
    return at->base;
  }
  NtsComOuter *outer = at->outer;
  const NtsComInterface *answered = &outer->cls->interfaces[at - outer->faces];
  IID iid = nts_iid(answered->iid_low, answered->iid_high);
  void *base = 0;
  typedef HRESULT(STDMETHODCALLTYPE * Query)(void *, const IID *, void **);
  HRESULT hr = ((Query)(*(void ***)outer->inner)[0])(outer->inner, &iid, &base);
  if (FAILED(hr) || base == 0) {
    fprintf(stderr,
            "nts: %s's base does not implement an interface it overrides "
            "(0x%08lx)\n",
            outer->cls->name, (unsigned long)hr);
    abort();
  }
  /* The reference the query took is this object's -- an aggregated
   * interface counts on its outer object -- so it is given back at once, and
   * the pointer lives as long as the inner, which this object holds. */
  ((ULONG(STDMETHODCALLTYPE *)(void *))(*(void ***)base)[2])(base);
  InterlockedCompareExchangePointer((void *volatile *)&at->base, base, 0);
  return at->base;
}

void *nts_com_answer(void *object) {
#ifdef NTS_PROVIDER_RC
  /* The compiled method answered the caller's reference; it is the one the
   * slot hands on. */
  return object;
#else
  /* Nothing is released without reference counting, so the program's
   * reference stays the program's and the caller is given one of its own. */
  return nts_com_addref(object);
#endif
}

void *nts_com_answer_string(NtsString *s) {
  NTS_NOT_REFUSED(s);
  HSTRING answered = 0;
  if (s != 0 && s->length > 0) {
    const uint16_t *units = 0;
    uint16_t *widened = 0;
    if (s->flags & NTS_TWO_BYTE) {
      units = NTS_ELEMENTS(s, uint16_t);
    } else {
      if ((widened = nts_storage_alloc((size_t)s->length * 2u)) == 0) {
        fprintf(stderr, "nts: out of memory\n");
        abort();
      }
      const unsigned char *bytes = NTS_ELEMENTS(s, unsigned char);
      for (uint32_t at = 0; at < s->length; at++) {
        widened[at] = bytes[at];
      }
      units = widened;
    }
    /* A string of its own, not a reference to the program's: the caller
     * keeps it after this returns. */
    HRESULT hr =
        WindowsCreateString((const wchar_t *)units, s->length, &answered);
    nts_storage_free(widened);
    if (FAILED(hr)) {
      fprintf(stderr,
              "nts: an override's string could not be answered (0x%08lx)\n",
              (unsigned long)hr);
      abort();
    }
  }
#ifdef NTS_PROVIDER_RC
  /* The method answered the caller's reference to its string. */
  if (s != 0) {
    nts_release((NtsHeader *)s);
  }
#endif
  return answered;
}

void *nts_com_state(void *instance) {
  /* `IUnknown` is the object's identity, which an aggregated interface asks
   * its outer object for: this runtime's identity face. */
  static const IID unknown = {0, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}};
  void *identity = 0;
  typedef HRESULT(STDMETHODCALLTYPE * Query)(void *, const IID *, void **);
  HRESULT hr = ((Query)(*(void ***)instance)[0])(instance, &unknown, &identity);
  if (FAILED(hr) || identity == 0 ||
      (*(void ***)identity)[0] != (void *)nts_com_outer_query) {
    fprintf(stderr, "nts: a field read of an object this program did not "
                    "compose\n");
    abort();
  }
  NtsComOuter *outer = nts_com_outer_of(identity);
  /* Lent: the instance holds the outer object, and the query's reference is
   * given back at once. */
  InterlockedDecrement(&outer->count);
  return outer->state;
}

void *nts_com_base(void *instance, uint64_t iid_low, uint64_t iid_high) {
  IID iid = nts_iid(iid_low, iid_high);
  void *answer = 0;
  typedef HRESULT(STDMETHODCALLTYPE * Query)(void *, const IID *, void **);
  typedef ULONG(STDMETHODCALLTYPE * Count)(void *);
  HRESULT hr = ((Query)(*(void ***)instance)[0])(instance, &iid, &answer);
  if (FAILED(hr) || answer == 0) {
    fprintf(stderr,
            "nts: `super` names an interface the object does not implement "
            "(0x%08lx)\n",
            (unsigned long)hr);
    abort();
  }
  /* A class overriding the interface answers its own face, with the base's
   * implementation behind it; one overriding none of it, the inner's own,
   * which is the base's. Either reference counts on the outer object. */
  if ((*(void ***)answer)[0] != (void *)nts_com_outer_query) {
    return answer;
  }
  void *base = nts_com_outer_base(answer);
  ((Count)(*(void ***)base)[1])(base);
  ((Count)(*(void ***)answer)[2])(answer);
  return base;
}

/* {AF86E2E0-B12D-4C6A-9C5A-D7AA65101E90} and IXamlMetadataProvider's
 * {A96251F0-2214-5D53-8746-CE99A2593CD7}. */
static const IID nts_iid_inspectable = {
    0xAF86E2E0,
    0xB12D,
    0x4C6A,
    {0x9C, 0x5A, 0xD7, 0xAA, 0x65, 0x10, 0x1E, 0x90}};
static const IID nts_iid_xaml_metadata = {
    0xA96251F0,
    0x2214,
    0x5D53,
    {0x87, 0x46, 0xCE, 0x99, 0xA2, 0x59, 0x3C, 0xD7}};

int32_t nts_com_outer_query(void *face, const void *iid, void **out) {
  NtsComOuter *outer = nts_com_outer_of(face);
  const IID *wanted = iid;
  NtsComFace *answer = 0;
  if (IsEqualGUID(wanted, &nts_iid_unknown) ||
      IsEqualGUID(wanted, &nts_iid_inspectable)) {
    answer = &outer->identity;
  } else if (outer->provider != 0 &&
             IsEqualGUID(wanted, &nts_iid_xaml_metadata)) {
    answer = &outer->metadata;
  } else {
    for (uint32_t at = 0; at < outer->cls->count; at++) {
      IID own = nts_iid(outer->cls->interfaces[at].iid_low,
                        outer->cls->interfaces[at].iid_high);
      if (IsEqualGUID(wanted, &own)) {
        answer = &outer->faces[at];
        break;
      }
    }
  }
  if (answer != 0) {
    InterlockedIncrement(&outer->count);
    *out = answer;
    return S_OK;
  }
  return (*(const NtsUnknownTable **)outer->inner)
      ->query_interface(outer->inner, wanted, out);
}

uint32_t nts_com_outer_addref(void *face) {
  return (uint32_t)InterlockedIncrement(&nts_com_outer_of(face)->count);
}

uint32_t nts_com_outer_release(void *face) {
  NtsComOuter *outer = nts_com_outer_of(face);
  LONG left = InterlockedDecrement(&outer->count);
  if (left == 0) {
    /* Held against a re-entrant release while the base tears down. */
    outer->count = 1;
    if (outer->provider != 0) {
      nts_unknown_release(outer->provider);
    }
    nts_unknown_release(outer->inner);
    if (outer->state != 0) {
      nts_release((NtsHeader *)outer->state);
    }
    nts_storage_free(outer);
  }
  return (uint32_t)left;
}

int32_t nts_com_outer_iids(void *face, uint32_t *count, void **iids) {
  (void)face;
  *count = 0;
  *iids = 0;
  return S_OK;
}

int32_t nts_com_outer_name(void *face, void **name) {
  const char *text = nts_com_outer_of(face)->cls->name;
  wchar_t wide[256];
  int length = MultiByteToWideChar(CP_UTF8, 0, text, -1, wide, 256);
  return WindowsCreateString(wide, length > 0 ? (UINT32)length - 1 : 0,
                             (HSTRING *)name);
}

int32_t nts_com_outer_trust(void *face, int32_t *level) {
  (void)face;
  *level = 0; /* BaseTrust */
  return S_OK;
}

/* IXamlMetadataProvider's three methods, forwarded to WinUI's own
 * (`XamlControlsXamlMetaDataProvider`), which is what a XAML project
 * generates for an application with no types of its own. `GetXamlType`
 * takes a `TypeName` -- an HSTRING and an int, sixteen bytes, which Win64
 * passes by pointer -- and it is passed on as it came. */
static HRESULT STDMETHODCALLTYPE nts_com_metadata_type(void *face, void *type,
                                                       void **out) {
  void *provider = nts_com_outer_of(face)->provider;
  return ((HRESULT(STDMETHODCALLTYPE *)(void *, void *, void **))(
      *(void ***)provider)[6])(provider, type, out);
}
static HRESULT STDMETHODCALLTYPE nts_com_metadata_full(void *face, HSTRING name,
                                                       void **out) {
  void *provider = nts_com_outer_of(face)->provider;
  return ((HRESULT(STDMETHODCALLTYPE *)(void *, HSTRING, void **))(
      *(void ***)provider)[7])(provider, name, out);
}
static HRESULT STDMETHODCALLTYPE nts_com_metadata_xmlns(void *face,
                                                        UINT32 *count,
                                                        void **out) {
  void *provider = nts_com_outer_of(face)->provider;
  return ((HRESULT(STDMETHODCALLTYPE *)(void *, UINT32 *, void **))(
      *(void ***)provider)[8])(provider, count, out);
}

static const void *const nts_com_identity_table[] = {
    (const void *)nts_com_outer_query,   (const void *)nts_com_outer_addref,
    (const void *)nts_com_outer_release, (const void *)nts_com_outer_iids,
    (const void *)nts_com_outer_name,    (const void *)nts_com_outer_trust};
static const void *const nts_com_metadata_table[] = {
    (const void *)nts_com_outer_query,   (const void *)nts_com_outer_addref,
    (const void *)nts_com_outer_release, (const void *)nts_com_outer_iids,
    (const void *)nts_com_outer_name,    (const void *)nts_com_outer_trust,
    (const void *)nts_com_metadata_type, (const void *)nts_com_metadata_full,
    (const void *)nts_com_metadata_xmlns};

/* A runtime class activated by name as `iid`, for the runtime's own use:
 * WinUI's metadata provider. NULL where it cannot be. */
static void *nts_com_activate_named(const wchar_t *name, const IID *iid) {
  HSTRING_HEADER header;
  HSTRING reference = 0;
  void *made = 0;
  if (FAILED(WindowsCreateStringReference(name, (UINT32)wcslen(name), &header,
                                          &reference)) ||
      FAILED(RoActivateInstance(reference, (IInspectable **)&made)) ||
      made == 0) {
    return 0;
  }
  void *answer = 0;
  HRESULT hr =
      (*(const NtsUnknownTable **)made)->query_interface(made, iid, &answer);
  nts_unknown_release(made);
  return SUCCEEDED(hr) ? answer : 0;
}

void *nts_com_compose(NtsComClass *cls) {
  if (cls->factory == 0) {
    NtsString *base = nts_string_from_cstring(cls->base);
    IID wanted = nts_iid(cls->factory_low, cls->factory_high);
    cls->factory = nts_factory(base, &wanted);
    nts_release((NtsHeader *)base);
  }
  NtsComOuter *outer = nts_storage_runtime_zeroed(
      1, sizeof *outer + (size_t)cls->count * sizeof(NtsComFace));
  if (outer == 0) {
    fprintf(stderr, "nts: out of memory composing %s\n", cls->name);
    abort();
  }
  outer->count = 1;
  outer->cls = cls;
  outer->identity = (NtsComFace){nts_com_identity_table, outer};
  outer->metadata = (NtsComFace){nts_com_metadata_table, outer};
  for (uint32_t at = 0; at < cls->count; at++) {
    outer->faces[at] = (NtsComFace){cls->interfaces[at].table, outer};
  }
  /* The fields hold their initial values before the base is made, so an
   * override the base calls while it composes reads them as JavaScript's
   * would. */
  if (cls->make_state != 0) {
    outer->state = cls->make_state();
  }
  if (cls->xaml_metadata) {
    outer->provider = nts_com_activate_named(
        L"Microsoft.UI.Xaml.XamlTypeInfo.XamlControlsXamlMetaDataProvider",
        &nts_iid_xaml_metadata);
  }
  typedef HRESULT(STDMETHODCALLTYPE * Create)(void *, void *, void **, void **);
  HRESULT hr = ((Create)(*(void ***)cls->factory)[cls->create_slot])(
      cls->factory, &outer->identity, &outer->inner, &outer->instance);
  if (FAILED(hr) || outer->inner == 0 || outer->instance == 0) {
    fprintf(stderr, "nts: %s could not be composed over %s (0x%08lx)\n",
            cls->name, cls->base, (unsigned long)hr);
    abort();
  }
  /* The instance's reference is this object's count, taken by the factory;
   * the creation reference is given back, leaving the program's. */
  InterlockedDecrement(&outer->count);
  return outer->instance;
}

/* The classes the program registered when it loaded, by name. A handful,
 * each composed where its `new` is written, so a list is the whole of it. */
typedef struct NtsComRegistered {
  NtsComClass *cls;
  struct NtsComRegistered *next;
} NtsComRegistered;
static NtsComRegistered *nts_com_registered;

void nts_com_register(NtsComClass *cls) {
  NtsComRegistered *entry = nts_storage_runtime_alloc(sizeof *entry);
  if (entry == 0) {
    abort();
  }
  entry->cls = cls;
  entry->next = nts_com_registered;
  nts_com_registered = entry;
}

void *nts_com_compose_named(const NtsString *name) {
  NTS_NOT_REFUSED(name);
  for (NtsComRegistered *at = nts_com_registered; at != 0; at = at->next) {
    const char *registered = at->cls->name;
    size_t length = strlen(registered);
    if (length == name->length && !(name->flags & NTS_TWO_BYTE) &&
        memcmp(NTS_ELEMENTS(name, unsigned char), registered, length) == 0) {
      return nts_com_compose(at->cls);
    }
  }
  fprintf(stderr, "nts: no class the program wrote over a Windows Runtime "
                  "class is registered under that name\n");
  abort();
}

NtsView *nts_winrt_received(void *elements, uint32_t count, double kind) {
  NtsView *view = nts_view_from_elements(elements, (double)count, kind);
  CoTaskMemFree(elements);
  return view;
}

void nts_winrt_received_handles(NtsArray *into, void *block, uint32_t count) {
  if (into->header.length != count) {
    fprintf(stderr, "nts: %u objects received into an array of %u\n",
            (unsigned)count, (unsigned)into->header.length);
    abort();
  }
  if (count > 0) {
    memcpy(NTS_ITEMS(into, void *), block, (size_t)count * sizeof(void *));
  }
  CoTaskMemFree(block);
}

void *nts_winrt_array_items(const NtsArray *array) {
  return NTS_ITEMS(array, void *);
}

void *nts_winrt_alloc(double bytes) {
  void *block = CoTaskMemAlloc(bytes > 0 ? (SIZE_T)bytes : 1);
  if (block == 0) {
    fprintf(stderr, "nts: out of memory\n");
    abort();
  }
  /* Zeroed: an element a call fills and leaves unwritten reads as nothing,
   * and a NULL `HSTRING` is "". */
  memset(block, 0, bytes > 0 ? (size_t)bytes : 1);
  return block;
}

void nts_winrt_free(void *block) { CoTaskMemFree(block); }

NtsArray *nts_winrt_received_strings(void *block, uint32_t count) {
  NtsArray *strings = nts_array_new(&nts_desc_ref_acyclic, count);
  void **handles = block;
  for (uint32_t at = 0; at < count; at++) {
    NTS_ITEMS(strings, NtsString *)[at] = nts_string_from_hstring(handles[at]);
  }
  CoTaskMemFree(block);
  return strings;
}

/* The message an `Error` thrown for a failed HRESULT carries: the code, and
 * the system's text for it where it has one, in runtime storage
 * (`nts_storage_alloc`) that the compiled caller frees. */
char *nts_hresult_message(int32_t hr) {
  char text[512] = {0};
  DWORD written =
      FormatMessageA(FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS,
                     0, (DWORD)hr, 0, text, sizeof text, 0);
  while (written > 0 &&
         (text[written - 1] == '\n' || text[written - 1] == '\r' ||
          text[written - 1] == ' ' || text[written - 1] == '.')) {
    text[--written] = 0;
  }
  char *message = nts_storage_alloc(written + 32);
  if (message == 0) {
    abort();
  }
  if (written > 0) {
    snprintf(message, written + 32, "HRESULT 0x%08lx: %s",
             (unsigned long)(uint32_t)hr, text);
  } else {
    snprintf(message, written + 32, "HRESULT 0x%08lx",
             (unsigned long)(uint32_t)hr);
  }
  return message;
}

NTS_RUNTIME_SYMBOLS_END
