// run: check
//
// Every class this value may hold reaches one `kind`, so nothing is compared.
// The expression before the dot still runs once, before the arguments, and one
// that holds no class is a TypeError. It was dropped. The control calls a
// method of an object. An outcome because the JVM declines storing the
// constructor in the slots of the union's layout (NTS4001, #867).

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

class Cup {
  static size = 3;
  static kind(of: string): string {
    return "cup" + of;
  }
}
class Mug extends Cup {}

let asked = 0;
function pick(n: number): typeof Cup {
  asked++;
  if (n > 5) throw new RangeError("no cup");
  return n > 0 ? Mug : Cup;
}

export function evaluatedOnce(n: number): string {
  asked = 0;
  return attempt(() => pick(n).kind(note("a")) + pick(n).size) + asked;
}

function absent(cup: typeof Cup | undefined): string {
  return cup!.kind(note("a"));
}

export function missing(n: number): string {
  return attempt(() => absent(n > 0 ? Mug : undefined));
}

class Coin {
  kind(of: string): string {
    return "coin" + of;
  }
}
function ofAnObject(coin: Coin | undefined): string {
  return coin!.kind(note("a"));
}

export function control(n: number): string {
  return attempt(() => ofAnObject(n > 0 ? new Coin() : undefined));
}
