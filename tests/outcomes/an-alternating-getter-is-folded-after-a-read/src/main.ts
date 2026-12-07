// run: check

class Alternating {
  reads = 0;

  get flag(): boolean {
    this.reads++;
    return this.reads % 2 === 1;
  }
}

export function subject(n: number): number {
  const state = new Alternating();
  if (state.flag) return state.flag ? n + 1 : n + 2;
  return n + 3;
}
