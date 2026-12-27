/* The runtime's arrays of strings are never cycle candidates (#1461).
 *
 * `split`, `Object.keys`, the command line and a C `string[]` each make an
 * array whose every element is a string, which holds no reference: such an
 * array cannot be in a cycle of its own, and carries the descriptor a
 * `string[]` the compiler makes gets (`nts_desc_ref_acyclic`). So a release
 * that leaves it above zero buffers nothing and adds no candidate.
 *
 * The control is the same release of an array of references with the cyclic
 * descriptor: it is buffered and counted. Built with `NTS_PROVIDER_RC`, with
 * and without AddressSanitizer. */
#include "nts_runtime.h"
#include <stdio.h>

static int failures;
static void check(const char *name, bool holds) {
  printf("%s %s\n", holds ? "ok" : "FAIL", name);
  failures += !holds;
}

/* Release `array` while another owner still holds it, and say whether that
 * release offered it to the collector. The other owner then lets go. */
static bool buffered_by_a_release_above_zero(NtsArray *array) {
  nts_retain(&array->header);
  size_t before = nts_cycle_candidates();
  nts_release(&array->header);
  bool buffered = nts_cycle_candidates() != before ||
                  (array->header.flags & NTS_BUFFERED) != 0;
  nts_release(&array->header);
  return buffered;
}

/* The command line's arrays are the process's own: a read hands out one more
 * reference, and giving it back always leaves the process's. */
static bool buffered_by_a_read(NtsArray *(*read)(void)) {
  size_t before = nts_cycle_candidates();
  NtsArray *array = read();
  nts_release(&array->header);
  return nts_cycle_candidates() != before ||
         (array->header.flags & NTS_BUFFERED) != 0;
}

int main(void) {
  static NtsCommandLineChar program[] = {'n', 't', 's', 0};
  static NtsCommandLineChar argument[] = {'x', 0};
  static NtsCommandLineChar *argv[] = {program, argument, NULL};
  nts_process_start();
  nts_command_line_capture(2, argv);
  NtsString *text = nts_string_from_cstring("a,b,c");
  NtsString *comma = nts_string_from_cstring(",");
  NtsString *empty = nts_string_from_cstring("");
  NtsMap *map = nts_map_new(NTS_KEY_STRING);
  nts_map_set(map, nts_value_of_reference((NtsHeader *)text, NTS_TAG_STRING),
              nts_value_of_undefined(), NTS_KEY_STRING);
  const char *items[] = {"x", "y", NULL};

  NtsArray *by_comma = nts_str_split(text, comma);
  check("split by a separator makes an acyclic array",
        by_comma->header.descriptor == &nts_desc_ref_acyclic);
  check("split by a separator is not buffered above zero",
        !buffered_by_a_release_above_zero(by_comma));
  NtsArray *by_unit = nts_str_split(text, empty);
  check("split by the empty separator makes an acyclic array",
        by_unit->header.descriptor == &nts_desc_ref_acyclic);
  check("split by the empty separator is not buffered above zero",
        !buffered_by_a_release_above_zero(by_unit));
  NtsArray *keys = nts_map_keys_str(map);
  check("Object.keys is not buffered above zero",
        !buffered_by_a_release_above_zero(keys));
  NtsArray *strings = nts_strings_from_cstrings(items, true);
  check("a C string[] is not buffered above zero",
        !buffered_by_a_release_above_zero(strings));
  check("reading argv buffers nothing",
        !buffered_by_a_read(nts_command_line_argv));
  check("reading execArgv buffers nothing",
        !buffered_by_a_read(nts_command_line_exec_argv));

  NtsArray *cyclic = nts_array_new(&nts_desc_ref, 0);
  check("the cyclic control is buffered above zero",
        buffered_by_a_release_above_zero(cyclic));

  nts_release((NtsHeader *)text);
  nts_release((NtsHeader *)comma);
  nts_release((NtsHeader *)empty);
  nts_release(&map->header);
  nts_collect_cycles();
  check("everything but the process's command line is reclaimed",
        nts_live_count() == nts_permanent_count());
  return failures != 0;
}
