export function indexed(n: number): number {
  const state = {flag: false};
  state.flag = false;
  const alias = state;
  alias.flag = n > 0;
  return state["flag"] ? 1 : 0;
}

export function optional(n: number): number {
  const state = {flag: false};
  state.flag = false;
  const alias = state;
  alias.flag = n > 0;
  return state?.flag ? 1 : 0;
}
