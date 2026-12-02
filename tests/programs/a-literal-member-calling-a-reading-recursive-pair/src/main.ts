// A captured literal member that hands its captured array to a pair of
// mutually recursive helpers which only read it. #1296's search asks whether
// the member can mutate anything once per call-graph component, so the pair
// is one component with no mutation, and the read after the member is kept.
// tests/refusals/a-literal-member-reaching-a-pop-in-a-recursive-pair is the
// same pair with a pop in one of its functions.

interface Target {
  touch(): number;
}

function ping(items: number[], count: number): number {
  return count > 0 ? pong(items, count - 1) : items.length;
}

function pong(items: number[], count: number): number {
  return ping(items, count) + (count === 0 ? items[0] : 0);
}

export function readAfterMateRead(value: number): number {
  const watched = [value * 3, 22, 33];
  const target: Target = {
    touch: () => (value > 0 ? ping(watched, 1) : 0),
  };
  const seen = target.touch();
  return seen + (watched[2] ?? -5);
}
