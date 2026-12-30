let reads = "";

class Named extends Error {
  override get name(): string {
    reads += "n";
    return "Named";
  }
}

class SetterFirst extends Error {
  override set name(_value: string) {}
  override get name(): string {
    reads += "p";
    return "Paired";
  }
}

class Messaged extends Error {
  override get message(): string {
    reads += "m";
    return "getter text";
  }
}

class EmptyMessage extends Error {
  override get message(): string { return ""; }
}

class Middle extends Messaged {
  override get name(): string {
    reads += "i";
    return "Inherited";
  }
}

class Leaf extends Middle {}

class Throwing extends Messaged {
  override get name(): never {
    reads += "!";
    throw "getter threw";
  }
}

class ThrowingMessage extends Error {
  override get message(): never {
    reads += "?";
    throw "message getter threw";
  }
}

function print(error: Error, route: number): string {
  if (route === 0) return String(error);
  if (route === 1) return `${error}`;
  if (route === 2) return error + "";
  if (route === 3) return [error].join();
  if (route === 4) return [error].toString();
  return error.toString();
}

function observe(error: Error, route: number): string {
  reads = "";
  let text: string;
  try {
    text = print(error, route);
  } catch (thrown) {
    text = String(thrown);
  }
  return text + "|" + reads;
}

export function name(route: number): string {
  return observe(new Named("stored"), route);
}

export function message(route: number): string {
  return observe(new Messaged(), route);
}

export function pairedAccessor(route: number): string {
  return observe(new SetterFirst("stored"), route);
}

export function ownMessage(route: number): string {
  return observe(new Messaged(""), route);
}

export function explicitUndefined(route: number): string {
  return observe(new Messaged(undefined), route);
}

export function inherited(route: number): string {
  return observe(new Leaf(), route);
}

export function throwing(route: number): string {
  return observe(new Throwing(), route);
}

export function throwingMessage(route: number): string {
  return observe(new ThrowingMessage(), route);
}

export function ownThrowingMessage(route: number): string {
  return observe(new ThrowingMessage("stored"), route);
}

export function emptyBackingMessage(): string {
  const error = new EmptyMessage();
  return String(error) + "|" + error.message.length;
}

console.log(String(new Leaf()));
