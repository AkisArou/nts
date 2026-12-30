let definitions = 0;

class SymbolChild extends Symbol {
  static { definitions += 1; }
}

class ErrorChild extends Error {
  static { definitions += 1; }
}

/** @returns {number} */
export function construction() {
  let result = definitions * 100;
  try {
    new SymbolChild();
  } catch (error) {
    if (error instanceof TypeError) result += 10;
  }
  if (new ErrorChild() instanceof ErrorChild) result += 1;
  return result;
}
