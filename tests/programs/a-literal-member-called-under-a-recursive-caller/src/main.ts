// A captured literal member reached through a recursive caller. The member
// writes a field that no indexed read derives from, so #1296's search must
// prove it harmless and keep it.
//
// The search used to refuse every member with a recursive caller, without
// looking for a read: it walked caller routes on a stack and gave up when a
// caller was already on it. It now gives every function one frame bound by
// all of its call sites, so a recursive route is one more edge.
// The control without the recursive call is
// tests/programs/a-literal-member-called-without-a-recursive-caller.

interface Target {
  setLastEventId(value: string): void;
}

class State {
  lastEventId = "";
}

function dispatch(target: Target, count: number): void {
  if (count > 0) dispatch(target, count - 1);
  target.setLastEventId("picked");
}

export function updateTheId(value: number): number {
  const state = new State();
  const target: Target = {
    setLastEventId: (id) => {
      state.lastEventId = id;
    },
  };
  const unrelated = [value * 3, value * 3 + 100];
  dispatch(target, value & 3);
  return state.lastEventId.length * 100 + (unrelated[value & 1] ?? 29);
}
