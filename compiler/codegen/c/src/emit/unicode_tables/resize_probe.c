/* Exercise the normal converter and allocator together. A correctly sized
 * result charges one rounded allocation and never asks realloc to move it. */
#define _POSIX_C_SOURCE 200809L
#define _XOPEN_SOURCE 700
#if defined(__APPLE__)
#define _DARWIN_C_SOURCE
#endif
#include "nts_runtime.h"
#include <stdio.h>
#include <stdlib.h>

static unsigned reallocs;

static void *counting_realloc(void *block, size_t bytes) {
  reallocs++;
  return realloc(block, bytes);
}

#define realloc counting_realloc
#include "nts_runtime.c"
#undef realloc
#include "nts_unicode.c"

static void convert(const uint16_t *input, uint32_t length, int source_wide,
                    int lower, const uint16_t *expected, uint32_t units,
                    int result_wide) {
  NtsString *source = nts_str_raw(length, source_wide);
  for (uint32_t at = 0; at < length; at++) {
    if (source_wide)
      NTS_ELEMENTS(source, uint16_t)[at] = input[at];
    else
      NTS_ELEMENTS(source, uint8_t)[at] = (uint8_t)input[at];
  }
  const int changed =
      length != units || memcmp(input, expected, length * sizeof(*input)) != 0;
  const size_t allocations = nts_counted_allocations();
  const size_t bytes = nts_live_bytes();
  const unsigned before = reallocs;
  NtsString *result =
      lower ? nts_str_to_lower_case(source) : nts_str_to_upper_case(source);
  const size_t exact = (NTS_STRING_UNITS +
                        ((size_t)units + 1u) * (result_wide ? 2u : 1u) + 15u) &
                       ~(size_t)15u;
  assert((result != source) == changed);
  assert(nts_counted_allocations() - allocations == (size_t)changed);
  assert(nts_live_bytes() - bytes == (changed ? exact : 0u));
  assert(reallocs == before);
  assert(result->length == units);
  assert(((result->flags & NTS_TWO_BYTE) != 0) == result_wide);
  if (result_wide) {
    uint16_t *output = NTS_ELEMENTS(result, uint16_t);
    assert(memcmp(output, expected, units * sizeof(*expected)) == 0);
    output[units] = 0;
  } else {
    uint8_t *output = NTS_ELEMENTS(result, uint8_t);
    for (uint32_t at = 0; at < units; at++)
      assert(output[at] == expected[at]);
    output[units] = 0;
  }
  nts_release(result);
  assert(source->length == length);
  nts_release(source);
}

static void population(void) {
  /* Grow by both less and more than the old allocation's spare, at lengths
   * that span allocator size classes and the bounded conversion buffer. */
  for (uint32_t length = 50; length <= 70; length++) {
    for (uint32_t growth = 1; growth <= 17; growth++) {
      uint16_t input[70];
      uint16_t expected[87];
      for (int wide = 0; wide <= 1; wide++) {
        input[0] = expected[0] = wide ? 0x03a9u : 'X';
        for (uint32_t at = 1, out = 1; at < length; at++) {
          if (at <= growth) {
            input[at] = 0x00dfu;
            expected[out++] = 'S';
            expected[out++] = 'S';
          } else {
            input[at] = expected[out++] = (uint16_t)('A' + at % 26u);
          }
        }
        convert(input, length, wide, 0, expected, length + growth, wide);
      }
    }
  }

  const uint16_t latin1[] = {'A', 0x00b5u, 0x00dfu};
  const uint16_t widened[] = {'A', 0x039cu, 'S', 'S'};
  convert(latin1, 3, 0, 0, widened, 4, 1);
  const uint16_t kelvin[] = {'x', 0x212au};
  const uint16_t narrowed[] = {'x', 'k'};
  convert(kelvin, 2, 1, 1, narrowed, 2, 0);
  /* Kelvin lowercases to ASCII. The next unit precludes the identity-tail
   * route, so the sole wide output must contribute its width from the gather.
   */
  const uint16_t gathered[] = {0x212au, '1', 0x4e00u, '2', '3', '4', 'x', '7'};
  const uint16_t gathered_lower[] = {'k', '1', 0x4e00u, '2',
                                     '3', '4', 'x',     '7'};
  convert(gathered, 8, 1, 1, gathered_lower, 8, 1);
  convert(widened, 4, 1, 0, widened, 4, 1);
  convert(narrowed, 2, 0, 1, narrowed, 2, 0);

  /* The first change is followed by a wide identity span. A final capital
   * letter ends that span for lowercasing and must still be converted. */
  const uint16_t identity_tail[] = {'A', 0x4e00, ' ', 0x4e01, '7'};
  const uint16_t identity_lower[] = {'a', 0x4e00, ' ', 0x4e01, '7'};
  const uint16_t changing_tail[] = {'A', 0x4e00, ' ', 0x4e01, 'B'};
  const uint16_t changing_lower[] = {'a', 0x4e00, ' ', 0x4e01, 'b'};
  convert(identity_tail, 5, 1, 1, identity_lower, 5, 1);
  convert(changing_tail, 5, 1, 1, changing_lower, 5, 1);
}

int main(void) {
  population();
#ifdef NTS_PROVIDER_RC
  const size_t count = nts_live_count();
  const size_t bytes = nts_live_bytes();
  NtsRegion *region = nts_region_open();
  population();
  nts_region_reset(region);
  assert(nts_live_count() == count);
  assert(nts_live_bytes() == bytes);
#endif
  puts("case conversion charges exactly one allocation for a changed result");
}
