// The read's index is a parameter that the call entering the recursion binds
// to a constant, and only the recursive call binds to the field the member
// writes. An analysis that evaluated each function once, with only its
// entering call's arguments, would fold the index to 0 and answer 110. The
// recursive call reads the field before the member writes it, so the answer is
// 330 whatever the member writes.

class State {
  cursor = 2;
}

interface Target {
  advance(): void;
}

function walk(target: Target, items: number[], at: number, count: number, state: State): number {
  if (count > 0) {
    return walk(target, items, state.cursor, count - 1, state) * 10;
  }
  target.advance();
  return items[at] ?? -5;
}

export function readAtBackEdgeCursor(value: number): number {
  const state = new State();
  const items = [11, 22, 33];
  const target: Target = {
    advance: () => {
      state.cursor = value & 3;
    },
  };
  return walk(target, items, 0, 1, state);
}
