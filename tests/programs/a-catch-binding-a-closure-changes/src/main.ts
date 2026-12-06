export function subject(n: number): number {
  try {
    throw false;
  } catch (flag) {
    if (flag === false) {
      const set = () => { flag = n > 0; };
      set();
      return flag ? 1 : 0;
    }
  }
  return -1;
}

// The same write occurs directly in the handler.
export function control(n: number): number {
  try {
    throw false;
  } catch (flag) {
    if (flag === false) {
      flag = n > 0;
      return flag ? 1 : 0;
    }
  }
  return -1;
}
