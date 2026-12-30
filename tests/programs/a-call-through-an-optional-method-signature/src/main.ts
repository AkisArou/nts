// zlib's optional interface method dispatch, with a required-method control.

interface OptionalSignal {
  throwIfAborted?(): number;
}

interface RequiredSignal {
  throwIfAborted(): number;
}

class Signal {
  throwIfAborted(): number { return 17; }
}

function callOptional(signal: OptionalSignal): number {
  return signal.throwIfAborted!();
}

function callRequired(signal: RequiredSignal): number {
  return signal.throwIfAborted();
}

export function optionalSignature(): number {
  return callOptional(new Signal());
}

export function requiredSignature(): number {
  return callRequired(new Signal());
}

interface Addon {
  name: string;
  init?(): string;
}

const withInit: Addon = { name: "ready", init: () => "ready" };
const withoutInit: Addon = { name: "missing" };

function catchMissing(run: () => void): string {
  try {
    run();
    return "returned";
  } catch (error) {
    return error instanceof TypeError ? "missing" : "wrong";
  }
}

export function callableField(n: number): string {
  if (n > 0) return withInit.init!();
  return catchMissing(() => { withoutInit.init!(); });
}
