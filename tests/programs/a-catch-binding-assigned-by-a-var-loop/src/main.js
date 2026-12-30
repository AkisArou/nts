/** @returns {number} */
export function writes() {
  let observed = 0;

  try {
    throw 1;
  } catch (value) {
    const prior = () => value === 2;
    if (!prior() && value === 1) observed += 1000;
    for (var value of [2]) {
      const current = () => value === 2;
      if (prior() && current()) observed += 100;
    }
    if (prior() && value === 2) observed += 10;
  }
  if (typeof value === "undefined") observed += 1;

  try {
    throw 1;
  } catch (item) {
    const prior = () => item === 1;
    for (let item of [2]) {
      const current = () => item === 2;
      if (prior() && current()) observed += 10000;
    }
    if (prior() && item === 1) observed += 100000;
  }
  return observed;
}
