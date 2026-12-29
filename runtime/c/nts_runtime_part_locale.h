/* Locales. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* What `toLocaleLowerCase` and `toLocaleUpperCase` ask of a locale: whether
 * its tag is well formed, and which of the four sets of casing rules its
 * language has. No locale data is read, so a program that only converts case
 * links none.
 *
 * The grammar is UTS #35's `unicode_locale_id`, as ECMA-402 requires it: BCP 47
 * without its grandfathered tags, extended languages, or a tag that is private
 * use alone. Nothing here can throw; -1 is the RangeError the lowering
 * raises. */

/* One subtag: `length` code units from `at`, all ASCII letters or digits. */
typedef struct NtsSubtag {
  uint32_t at;
  uint32_t length;
  uint32_t digits;
} NtsSubtag;

typedef struct NtsTagReader {
  const NtsString *tag;
  uint32_t next;
  bool valid;
  /* The subtag the grammar is looking at; a length of 0 past the last. */
  NtsSubtag now;
} NtsTagReader;

static uint32_t nts_tag_letter(const NtsString *tag, uint32_t at) {
  const uint32_t unit = nts_unit(tag, at);
  return unit - 'A' < 26u ? unit + 0x20u : unit;
}

static void nts_tag_advance(NtsTagReader *reader) {
  const uint32_t length = reader->tag->length;
  NtsSubtag now = {reader->next, 0, 0};
  while (reader->next < length) {
    const uint32_t unit = nts_tag_letter(reader->tag, reader->next);
    if (unit == '-') {
      break;
    }
    if (unit - '0' < 10u) {
      now.digits++;
    } else if (unit - 'a' >= 26u) {
      reader->valid = false;
    }
    now.length++;
    reader->next++;
  }
  /* A separator belongs to the subtag before it, so an empty subtag -- a
   * doubled, leading or trailing separator -- is not the end of the tag. */
  if (now.at <= length && (now.length == 0 || now.length > 8u)) {
    reader->valid = false;
  }
  reader->next++;
  reader->now = now;
}

static bool nts_subtag_alpha(NtsSubtag tag, uint32_t low, uint32_t high) {
  return tag.digits == 0 && tag.length >= low && tag.length <= high;
}

static bool nts_subtag_variant(const NtsTagReader *reader) {
  const NtsSubtag now = reader->now;
  return (now.length >= 5u && now.length <= 8u) ||
         (now.length == 4u && nts_unit(reader->tag, now.at) - '0' < 10u);
}

static bool nts_subtags_equal(const NtsString *tag, NtsSubtag a, NtsSubtag b) {
  if (a.length != b.length) {
    return false;
  }
  for (uint32_t each = 0; each < a.length; each++) {
    if (nts_tag_letter(tag, a.at + each) != nts_tag_letter(tag, b.at + each)) {
      return false;
    }
  }
  return true;
}

/* Whether the subtag now read is one of those between `from` and itself. */
static bool nts_subtag_repeats(const NtsTagReader *reader, uint32_t from) {
  NtsTagReader earlier = {reader->tag, from, true, {0, 0, 0}};
  for (nts_tag_advance(&earlier); earlier.now.at < reader->now.at;
       nts_tag_advance(&earlier)) {
    if (nts_subtags_equal(reader->tag, earlier.now, reader->now)) {
      return true;
    }
  }
  return false;
}

/* `unicode_language_id`: a language, then a script, a region and variants. */
static bool nts_tag_language(NtsTagReader *reader) {
  if (!nts_subtag_alpha(reader->now, 2, 3) &&
      !nts_subtag_alpha(reader->now, 5, 8)) {
    return false;
  }
  nts_tag_advance(reader);
  if (nts_subtag_alpha(reader->now, 4, 4)) {
    nts_tag_advance(reader);
  }
  if (nts_subtag_alpha(reader->now, 2, 2) ||
      (reader->now.length == 3u && reader->now.digits == 3u)) {
    nts_tag_advance(reader);
  }
  const uint32_t variants = reader->now.at;
  while (nts_subtag_variant(reader)) {
    if (nts_subtag_repeats(reader, variants)) {
      return false;
    }
    nts_tag_advance(reader);
  }
  return true;
}

/* A run of subtags of `low` to 8 characters. Whether there was one. */
static bool nts_tag_run(NtsTagReader *reader, uint32_t low) {
  bool any = false;
  while (reader->now.length >= low) {
    any = true;
    nts_tag_advance(reader);
  }
  return any;
}

/* `-u-`: attributes, then keywords, each a key and any number of types. */
static bool nts_tag_unicode_extension(NtsTagReader *reader) {
  bool any = nts_tag_run(reader, 3);
  while (reader->now.length == 2u) {
    if (nts_tag_letter(reader->tag, reader->now.at + 1u) - 'a' >= 26u) {
      return false;
    }
    any = true;
    nts_tag_advance(reader);
    nts_tag_run(reader, 3);
  }
  return any;
}

/* `-t-`: a language, then fields, each a key and one value or more. */
static bool nts_tag_transform_extension(NtsTagReader *reader) {
  bool any = false;
  if (nts_subtag_alpha(reader->now, 2, 8)) {
    any = true;
    if (!nts_tag_language(reader)) {
      return false;
    }
  }
  while (reader->now.length == 2u) {
    if (nts_tag_letter(reader->tag, reader->now.at) - 'a' >= 26u ||
        nts_unit(reader->tag, reader->now.at + 1u) - '0' >= 10u) {
      return false;
    }
    any = true;
    nts_tag_advance(reader);
    if (!nts_tag_run(reader, 3)) {
      return false;
    }
  }
  return any;
}

static bool nts_tag_is_valid(const NtsString *tag, NtsSubtag *language) {
  NtsTagReader reader = {tag, 0, true, {0, 0, 0}};
  nts_tag_advance(&reader);
  *language = reader.now;
  if (!nts_tag_language(&reader)) {
    return false;
  }
  uint64_t seen = 0;
  while (reader.now.length == 1u) {
    const uint32_t singleton = nts_tag_letter(tag, reader.now.at);
    const uint32_t each =
        singleton - '0' < 10u ? singleton - '0' + 26u : (singleton - 'a') & 31u;
    const uint64_t bit = UINT64_C(1) << each;
    if ((seen & bit) != 0) {
      return false;
    }
    seen |= bit;
    nts_tag_advance(&reader);
    bool taken = false;
    if (singleton == 'u') {
      taken = nts_tag_unicode_extension(&reader);
    } else if (singleton == 't') {
      taken = nts_tag_transform_extension(&reader);
    } else {
      taken = nts_tag_run(&reader, singleton == 'x' ? 1u : 2u);
    }
    if (!taken) {
      return false;
    }
    if (singleton == 'x') {
      break;
    }
  }
  return reader.valid && reader.now.length == 0;
}

/* The casing rules of a language, by its two-letter code or the codes CLDR
 * makes an alias of it. */
static int nts_casing_of_language(const char *language) {
  static const struct {
    char code[4];
    int casing;
  } languages[] = {
      {"az", NTS_CASING_TURKIC},      {"aze", NTS_CASING_TURKIC},
      {"azj", NTS_CASING_TURKIC},     {"tr", NTS_CASING_TURKIC},
      {"tur", NTS_CASING_TURKIC},     {"lt", NTS_CASING_LITHUANIAN},
      {"lit", NTS_CASING_LITHUANIAN}, {"el", NTS_CASING_GREEK},
      {"ell", NTS_CASING_GREEK},      {"gre", NTS_CASING_GREEK},
  };
  for (size_t each = 0; each < sizeof(languages) / sizeof(languages[0]);
       each++) {
    if (strcmp(languages[each].code, language) == 0) {
      return languages[each].casing;
    }
  }
  return NTS_CASING_ROOT;
}

double nts_casing_of_locale(const NtsString *tag) {
  NTS_NOT_REFUSED(tag);
  NtsSubtag language;
  if (!nts_tag_is_valid(tag, &language)) {
    return -1;
  }
  char code[4] = {0};
  if (language.length >= sizeof(code)) {
    return NTS_CASING_ROOT;
  }
  for (uint32_t each = 0; each < language.length; each++) {
    code[each] = (char)nts_tag_letter(tag, language.at + each);
  }
  return nts_casing_of_language(code);
}

/* The language of the host's own locale, as ICU finds it for node: the
 * process's message locale where something set one, and otherwise the
 * environment's `LC_ALL`, `LC_MESSAGES` or `LANG`, the first that says
 * something. Windows answers with the user's locale. */
double nts_casing_of_host(void) {
  char code[4] = {0};
#ifdef _WIN32
  WCHAR name[LOCALE_NAME_MAX_LENGTH];
  if (GetUserDefaultLocaleName(name, LOCALE_NAME_MAX_LENGTH) == 0) {
    return NTS_CASING_ROOT;
  }
#else
  const char *name = setlocale(LC_MESSAGES, NULL);
  if (name == NULL || strcmp(name, "C") == 0 || strcmp(name, "POSIX") == 0) {
    static const char *const variables[] = {"LC_ALL", "LC_MESSAGES", "LANG"};
    name = NULL;
    for (size_t each = 0; each < 3 && (name == NULL || name[0] == 0); each++) {
      name = getenv(variables[each]);
    }
  }
  if (name == NULL) {
    return NTS_CASING_ROOT;
  }
#endif
  for (uint32_t each = 0; name[each] != 0; each++) {
    const uint32_t letter = (uint32_t)name[each] | 0x20u;
    if (letter - 'a' >= 26u) {
      break;
    }
    if (each + 1u >= sizeof(code)) {
      return NTS_CASING_ROOT;
    }
    code[each] = (char)letter;
  }
  return nts_casing_of_language(code);
}
