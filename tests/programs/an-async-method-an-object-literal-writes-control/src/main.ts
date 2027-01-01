// The control of `tests/programs/an-async-method-an-object-literal-writes`: the
// same functions written as arrow properties, and one object behind the interface.
export async function captured(n: number): Promise<number> {
  const one = { run: async () => 3 + n };
  return one.run();
}

interface Job {
  run: () => Promise<number>;
}

async function twice(job: Job): Promise<number> {
  return (await job.run()) * 10 + (await job.run());
}

function made(n: number): Job {
  return { run: async () => (n % 2 === 0 ? n : 7) };
}

export async function behind(n: number): Promise<number> {
  return (await twice(made(n | 0))) * 100 + 11;
}
