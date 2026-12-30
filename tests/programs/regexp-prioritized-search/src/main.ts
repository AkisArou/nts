function end(pattern: RegExp, subject: string, start = 0): number {
  pattern.lastIndex = start;
  return pattern.test(subject) ? pattern.lastIndex : -1 - pattern.lastIndex;
}

// The disjoint prefix selects the second arm immediately. The overlapping
// prefix has to keep the second arm alive through the first arm's failure.
export function disjoint(): number {
  return end(/(?:ab|cd)e/y, "cde");
}

export function overlap(): number {
  return end(/(?:ab|ad)e/y, "ade");
}

// These differ only in which path owns an earlier accept.
export function firstAlternative(): number {
  return end(/a|abc/y, "abc");
}

export function firstAlternativeFailsLate(): number {
  return end(/abc|a/y, "abx");
}

export function longerFirstAlternative(): number {
  return end(/abc|a/y, "abc");
}

export function greedyDisjointFollow(): number {
  return end(/[ab]+c/g, "aaabbc");
}

export function greedyOverlappingFollow(): number {
  return end(/[ab]+b/g, "aaabbc");
}

export function lazyOverlappingFollow(): number {
  return end(/[ab]+?b/g, "aaabbc");
}

// Later starts stay live while a preferred start reads the same positions.
export function laterStartAfterLateFailure(): number {
  return end(/aaaaab|ac/g, "aaaaaaaaaac");
}

export function stickyAfterLateFailure(): number {
  return end(/aaaaab|ac/y, "aaaaaaaaaac");
}

// An observed capture and an empty counted iteration retain their original
// capture/reset and progress semantics.
export function capturesMustBeRestored(): number {
  return end(/(?:a|(b))+\1c/y, "ababbc");
}

export function noCaptureToRestore(): number {
  return end(/(?:a|(b))+c/y, "ababbc");
}

export function emptyIteration(): number {
  return end(/(?:a?)*b/y, "b");
}

export function nonEmptyIteration(): number {
  return end(/a*b/y, "b");
}

export function foldedOverlap(): number {
  return end(/kB|Kd/iyu, "Kd");
}

export function exactDisjointPrefix(): number {
  return end(/kB|Kd/yu, "Kd");
}

export function unicodeStartsAtLead(): number {
  return end(/\u{10400}a|\uDC00/uy, "𐐀a", 1);
}

export function legacyCanStartAtTrail(): number {
  return end(/\uD801a|\uDC00/y, "𐐀a", 1);
}

export function unicodeSkipsPairedTrail(): number {
  return end(/\uDC00|z/gu, "𐐀\uDC00", 1);
}

export function unicodeSetsSkipPairedTrail(): number {
  return end(/\uDC00|z/gv, "𐐀\uDC00", 1);
}

export function unicodeCannotEndInsidePair(): number {
  return end(/a\uD801|a\u{10400}/uy, "a𐐀");
}

export function legacyCanEndInsidePair(): number {
  return end(/a\uD801|a\uD801\uDC00/y, "a𐐀");
}
