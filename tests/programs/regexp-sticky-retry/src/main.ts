// Which starts a literal matcher tries. A sticky search tries only the one it
// is given; a sliding one retries later starts. Each export reports one test as
// the `lastIndex` it leaves, negated past -1 on a miss.
//
// The C matcher spells a retry as a jump back to its candidate start, and a
// failing step as a jump to its backtrack. These cases cover a matcher with
// neither, with only one of them, and with both, so a label written without
// its jump would fail a strict C build here.

function score(hit: boolean, lastIndex: number): number {
  return hit ? lastIndex : -1 - lastIndex;
}

// Sticky, no `u`: no retry.
export function stickyHit(): number {
  const pattern = /a/y;
  const hit = pattern.test("ab");
  return score(hit, pattern.lastIndex);
}

export function stickyAgain(): number {
  const pattern = /a/y;
  pattern.test("ab");
  const hit = pattern.test("ab");
  return score(hit, pattern.lastIndex);
}

export function stickyMiss(): number {
  const pattern = /b/y;
  const hit = pattern.test("ab");
  return score(hit, pattern.lastIndex);
}

// Sticky under `u` with a first set: the search finds a set member and
// rejects any that is not its start, so it never skips past a pair.
export function stickyUnicodeAtPair(): number {
  const pattern = /[a-z]/uy;
  const hit = pattern.test("\u{1F600}a");
  return score(hit, pattern.lastIndex);
}

// Inside a pair the search starts at its lead, which is not a member. A skip
// past the trail would instead find the `a` after it.
export function stickyUnicodeInsidePair(): number {
  const pattern = /[a-z]/uy;
  pattern.lastIndex = 1;
  const hit = pattern.test("\u{1F600}a");
  return score(hit, pattern.lastIndex);
}

export function stickyUnicodeAfterPair(): number {
  const pattern = /[a-z]/uy;
  pattern.lastIndex = 2;
  const hit = pattern.test("\u{1F600}a");
  return score(hit, pattern.lastIndex);
}

// Controls that slide: the same patterns without `y` retry later starts.
export function slidingHit(): number {
  const pattern = /a/g;
  const hit = pattern.test("ba");
  return score(hit, pattern.lastIndex);
}

// Starting inside a pair, a sliding search starts at its lead and moves past
// the whole pair to the `a`.
export function slidingUnicode(): number {
  const pattern = /[a-z]/gu;
  pattern.lastIndex = 1;
  const hit = pattern.test("\u{1F600}a");
  return score(hit, pattern.lastIndex);
}

// The unicode skip itself: the first trail the search finds is the pair's,
// which no match starts inside, so it retries past the pair and finds the
// lone trail after the `x`.
export function slidingUnicodeSkip(): number {
  const pattern = /[\udc00-\udfff]/gu;
  const hit = pattern.test("\u{10400}x\udc01");
  return score(hit, pattern.lastIndex);
}

// No step can fail: the empty pattern matches at its first start.
export function emptySliding(): number {
  const pattern = /(?:)/g;
  pattern.lastIndex = 1;
  const hit = pattern.test("ab");
  return score(hit, pattern.lastIndex);
}

export function emptySticky(): number {
  const pattern = /(?:)/y;
  pattern.lastIndex = 2;
  const hit = pattern.test("ab");
  return score(hit, pattern.lastIndex);
}

// Alternatives none of which can fail: the second alternative is saved for a
// failure that never comes, so the search never resumes it.
export function emptyAlternatives(): number {
  const pattern = /||/g;
  pattern.lastIndex = 1;
  const hit = pattern.test("ab");
  return score(hit, pattern.lastIndex);
}

export function emptyAlternativesSticky(): number {
  const pattern = /||/y;
  pattern.lastIndex = 2;
  const hit = pattern.test("ab");
  return score(hit, pattern.lastIndex);
}

// An empty first alternative cannot fail, so the second, saved for a failure
// that never comes, is never reached, nor is the table of its set (more
// ranges than are tested inline). Its control tries the set first; the set
// differs, since matchers share an equal set's table.
export function emptyFirstAlternative(): number {
  const pattern = /(?:|[acegi])/g;
  pattern.lastIndex = 1;
  const hit = pattern.test("b");
  return score(hit, pattern.lastIndex);
}

export function emptyLastAlternative(): number {
  const pattern = /(?:[bdfhj]|)/g;
  pattern.lastIndex = 1;
  const hit = pattern.test("b");
  return score(hit, pattern.lastIndex);
}

// An end assertion can fail, and sticky never retries.
export function endSticky(): number {
  const pattern = /$/y;
  const hit = pattern.test("ab");
  return score(hit, pattern.lastIndex);
}

export function endStickyAtEnd(): number {
  const pattern = /$/y;
  pattern.lastIndex = 2;
  const hit = pattern.test("ab");
  return score(hit, pattern.lastIndex);
}

console.log(
  [
    stickyHit(),
    stickyAgain(),
    stickyMiss(),
    stickyUnicodeAtPair(),
    stickyUnicodeInsidePair(),
    stickyUnicodeAfterPair(),
    slidingHit(),
    slidingUnicode(),
    slidingUnicodeSkip(),
    emptySliding(),
    emptySticky(),
    emptyAlternatives(),
    emptyAlternativesSticky(),
    emptyFirstAlternative(),
    emptyLastAlternative(),
    endSticky(),
    endStickyAtEnd(),
  ].join(" "),
);
