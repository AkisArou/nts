let inlineOrder = 0;
let namedOrder = 0;
let definitionOrder = 0;
let abruptOrder = 0;

class Inline extends class {
  static { inlineOrder = 1; }
} {
  static { inlineOrder = inlineOrder * 10 + 2; }
  constructor() {
    try { return; }
    finally { super(); }
  }
}

class Base {
  static { namedOrder = 1; }
}

class Named extends Base {
  static { namedOrder = namedOrder * 10 + 2; }
  constructor() {
    try { return; }
    finally { super(); }
  }
}

class Ordered extends class {
  static { definitionOrder = 1; }
} {
  [(definitionOrder = definitionOrder * 10 + 2, "tag")]() {}
  static { definitionOrder = definitionOrder * 10 + 3; }
}

try {
  class Invalid extends class {
    static { abruptOrder = 1; }
  } {
    [(abruptOrder = abruptOrder * 10 + 2, "tag")]() {}
    static ["prototype"]() {}
    [(abruptOrder = abruptOrder * 10 + 3, "later")]() {}
  }
} catch (error) {
  if (error instanceof TypeError) abruptOrder = abruptOrder * 10 + 4;
}

/** @returns {number} */
export function order() {
  new Inline();
  new Inline();
  new Named();
  new Named();
  new Ordered();
  new Ordered();
  return inlineOrder * 10000000 + namedOrder * 1000000 + definitionOrder * 1000 + abruptOrder;
}
