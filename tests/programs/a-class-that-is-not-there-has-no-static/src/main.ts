// A static reached through a value that holds no class is a TypeError, as any
// member of `undefined` is, whether the value could hold one class or several. The
// site names the class it runs, so what the value would have said has to be
// asked first. The control asks the same of an object.

let log = "";
function note(what: string): string {
  log += what;
  return what;
}
function attempt(run: () => string): string {
  log = "";
  try {
    return run() + "|" + log;
  } catch (error) {
    return (error as Error).name + ": " + (error as Error).message + "|" + log;
  }
}

class Lamp {
  static watts = 1;
  static kind(of: string): string {
    return "lamp" + of;
  }
  static get rated(): string {
    return "lamp";
  }
}
class Led extends Lamp {
  static override watts = 2;
  static override kind(of: string): string {
    return "led" + of;
  }
  static override get rated(): string {
    return "led";
  }
}

function onlyOne(lamp: { held?: typeof Lamp }, n: number): string {
  return lamp.held!.kind(note("a")) + lamp.held!.rated + lamp.held!.watts + n;
}

export function oneClass(n: number): string {
  return attempt(() => onlyOne(n > 0 ? { held: Led } : {}, n));
}

export function oneClassStored(n: number): string {
  const store = (lamp: { held?: typeof Lamp }): string => {
    lamp.held!.watts = 5;
    lamp.held!.watts += 1;
    return Lamp.watts + "," + Led.watts;
  };
  const said = attempt(() => store(n > 0 ? { held: Led } : {}));
  Led.watts = 2;
  return said;
}

class Pen {
  static kind(of: string): string {
    return "pen" + of;
  }
}
class Quill extends Pen {
  static override kind(of: string): string {
    return "quill" + of;
  }
}

function several(pen: typeof Pen | null | undefined): string {
  return pen!.kind(note("a"));
}

export function severalClasses(n: number): string {
  return attempt(() => several(n > 5 ? Pen : n > 0 ? Quill : n > -5 ? null : undefined));
}

class Coin {
  constructor(readonly worth: number) {}
  kind(of: string): string {
    return "coin" + this.worth + of;
  }
}

function ofAnObject(coin: Coin | undefined): string {
  return coin!.kind(note("a"));
}

export function control(n: number): string {
  return attempt(() => ofAnObject(n > 0 ? new Coin(n) : undefined));
}
