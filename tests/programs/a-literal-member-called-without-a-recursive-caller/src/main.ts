// The control for tests/programs/a-literal-member-called-under-a-recursive-caller:
// the same member and read, with a caller that does not call itself.

interface Target {
  setLastEventId(value: string): void;
}

class State {
  lastEventId = "";
}

function dispatch(target: Target, count: number): void {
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
