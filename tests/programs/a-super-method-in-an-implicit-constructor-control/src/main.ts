class Base {
  value: number;
  written = 0;

  constructor(value: number) {
    this.value = value;
  }

  score(value: number): number {
    return this.value + value;
  }

  get amount(): number {
    return 2 * this.value + 1;
  }

  set amount(value: number) {
    this.written = 3 * value;
  }
}

class Middle extends Base {
  constructor(value: number) {
    super(value);
  }

  methodResult = super.score(3);
  getterResult = super.amount;
  setterResult = (super.amount = this.value + 5);

  override score(value: number): number {
    return 100 + this.value + value;
  }

  override get amount(): number {
    return 200 + 2 * this.value + 1;
  }

  override set amount(value: number) {
    this.written = 300 + 3 * value;
  }
}

class Leaf extends Middle {
  constructor(value: number) {
    super(value);
  }

  override score(value: number): number {
    return 400 + this.value + value;
  }

  override get amount(): number {
    return 500 + 2 * this.value + 1;
  }

  override set amount(value: number) {
    this.written = 600 + 3 * value;
  }
}

export function method(input: number): number {
  return new Leaf(input).methodResult;
}

export function getter(input: number): number {
  return new Leaf(input).getterResult;
}

export function setter(input: number): number {
  return new Leaf(input).written;
}
