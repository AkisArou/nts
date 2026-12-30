// `{ x }` is `{ x: x }`, and for a long time only one of them lowered.
//
// The checker supplies a property declaration and the binding read by its
// identifier. This exercises narrowing and shadowing through that binding.
//
// The explicit spelling is beside each subject on purpose. If a control ever
// refuses, this file has stopped being about shorthand.

function items(): number[] {
  return [3, 5, 7];
}

// --- a narrowed local -------------------------------------------------------

// Control: narrowed and used, no object anywhere.
export function narrowedBare(n: number): number {
  const first = items()[0];
  if (first === undefined) {
    return -1;
  }
  return first + n;
}

// Control: narrowed into an object, spelled out.
export function narrowedExplicit(n: number): number {
  const first = items()[0];
  if (first === undefined) {
    return -1;
  }
  const held = { first: first };
  return held.first + n;
}

// Subject.
export function narrowedShorthand(n: number): number {
  const first = items()[0];
  if (first === undefined) {
    return -1;
  }
  const held = { first };
  return held.first + n;
}

// Two of them, so the lookup is not right by having one candidate.
export function twoNarrowed(n: number): number {
  const xs = items();
  const first = xs[0];
  const second = xs[1];
  if (first === undefined || second === undefined) {
    return -1;
  }
  const pair = { first, second };
  return pair.first * 100 + pair.second + n;
}

// --- a local shadowing a module-scope name ----------------------------------
//
// The same spelling refers to different bindings in these two functions.

const doubled = 1000;

export function localShadows(n: number): number {
  const doubled = n + 1;
  const held = { doubled };
  return held.doubled;
}

export function moduleScopeWhenNotShadowed(n: number): number {
  const held = { doubled };
  return held.doubled + n;
}
