let inlineOrder = 0;
let namedOrder = 0;
let definitionOrder = 0;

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

/** @returns {number} */
export function order() {
  new Inline();
  new Inline();
  new Named();
  new Named();
  new Ordered();
  new Ordered();
  return inlineOrder * 10000 + namedOrder * 1000 + definitionOrder;
}
