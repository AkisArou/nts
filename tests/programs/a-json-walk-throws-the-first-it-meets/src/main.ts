// `JSON.stringify` throws at the first value it cannot write. The walk goes on
// past it, and a BigInt after a cycle once replaced the cycle's message.
//
// The controls have one failure each, or meet the BigInt first.

interface Link {
  name: string;
  next: Link | null;
}

function ring(n: number): Link {
  const link: Link = { name: "l" + n, next: null };
  link.next = link;
  return link;
}

function said(value: unknown): string {
  try {
    return JSON.stringify(value);
  } catch (error) {
    return error instanceof TypeError ? error.message.split("\n")[0]! : "another";
  }
}

export function cycleFirst(n: number): string {
  return said([ring(n), BigInt(n | 0)]);
}

export function bigintFirst(n: number): string {
  return said([BigInt(n | 0), ring(n)]);
}

export function control(n: number): string {
  return `${said([ring(n)])} ${said([n, BigInt(n | 0)])} ${said([n, "s"])}`;
}
