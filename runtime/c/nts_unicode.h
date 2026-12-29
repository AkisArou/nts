/* Unicode case conversion and normalization, which are tables rather than
 * algorithms.
 *
 * Declared apart from `nts_runtime.h` because the implementations are apart:
 * `nts_unicode.c` reads the generated `nts_unicode_tables.h` and
 * `nts_normalize.c` the generated `nts_normalize_tables.h` (the compiler's UCD
 * 17.0 model, printed at emission), and each is emitted only for a program
 * that calls one of its functions. Linking them unconditionally takes
 * `examples/hello` from 81 KB to 162 KB, which is a doubling to carry tables
 * the program never reads.
 *
 * Case conversion is `toLowerCase` and `toUpperCase`. The locale forms take
 * the NTS_CASING_* of a language with rules of its own (nts_runtime.h):
 * Azerbaijani and Turkish, Lithuanian, or Greek. Any other language converts by
 * the default mappings, which NTS_CASING_ROOT also asks for; the compiler calls
 * the default entries itself where it knows the language.
 *
 * Normalization is one entry per form, chosen by the compiler when the form is
 * a constant (only NFKC and NFKD carry the compatibility tables), and
 * `nts_str_normalize` with the form `nts_str_normalization_form` read from a
 * name at run time: 0 to 3 for NFC, NFD, NFKC and NFKD, -1 for any other name,
 * which the compiler turns into the RangeError before calling. Every result is
 * owned and may be the argument itself, retained, when nothing changes. */
#ifndef NTS_UNICODE_H
#define NTS_UNICODE_H

#include "nts_runtime.h"

NTS_RUNTIME_SYMBOLS_BEGIN

/* An unchanged case conversion retains and returns s. A changed answer
 * owns its units inline. Native HIR specializes consumers on that distinction.
 */
NtsString *nts_str_to_lower_case(const NtsString *s);
NtsString *nts_str_to_upper_case(const NtsString *s);

/* Borrow the input. Return a new owned inline string when a unit changes,
 * or NULL when the caller can keep using its input. */
NtsString *nts_str_to_lower_case_changed(const NtsString *s);
NtsString *nts_str_to_upper_case_changed(const NtsString *s);

/* Owned, and the argument itself, retained, when nothing changes. */
NtsString *nts_str_to_locale_lower_case(const NtsString *s, double casing);
NtsString *nts_str_to_locale_upper_case(const NtsString *s, double casing);

NtsString *nts_str_normalize_nfc(const NtsString *s);
NtsString *nts_str_normalize_nfd(const NtsString *s);
NtsString *nts_str_normalize_nfkc(const NtsString *s);
NtsString *nts_str_normalize_nfkd(const NtsString *s);
NtsString *nts_str_normalize(const NtsString *s, double form);
NTS_READS_ONLY double nts_str_normalization_form(const NtsString *name);

NTS_RUNTIME_SYMBOLS_END

#endif
