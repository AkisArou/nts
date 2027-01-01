// A private static belongs to the class that declares it alone: `this.#x`
// throws a TypeError where the method was called through a subclass, and
// `A.#x` answers whatever the method was called through.

class Vault {
  static #secret = 5;
  static open(): number {
    return this.#secret;
  }
  static byName(): number {
    return Vault.#secret;
  }
  static fill(n: number): number {
    this.#secret = n;
    return n;
  }
  static #turn(): string {
    return "turned";
  }
  static use(): string {
    return this.#turn();
  }
}
class Copy extends Vault {}

function outcome(run: () => string | number): string {
  try {
    return String(run());
  } catch (error) {
    return error instanceof TypeError ? error.message : "other";
  }
}

export function throughItsOwnClass(): string {
  return Vault.open() + "," + Vault.byName() + "," + Vault.use();
}

export function throughASubclass(): string {
  return outcome(() => Copy.open()) + "|" + outcome(() => Copy.use()) + "|" + Copy.byName();
}

export function written(n: number): string {
  Vault.fill(5);
  return outcome(() => Copy.fill(n)) + "|" + Vault.open();
}
