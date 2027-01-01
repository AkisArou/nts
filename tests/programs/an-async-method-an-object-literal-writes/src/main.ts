// **A literal's `async` method keeps what it captures.**
//
// A method that captures is kept in a field of its object. The field was found
// by the method's first word, which for `async run()` is `async`: nothing was
// stored, and the call went through a null pointer. The control writes the same
// methods as `run: async () => …`.
export async function captured(n: number): Promise<number> {
  const one = {
    async run() {
      return 3 + n;
    },
  };
  return one.run();
}

interface Job {
  run(): Promise<number>;
}

class Fixed {
  async run(): Promise<number> {
    return 1;
  }
}

async function twice(job: Job): Promise<number> {
  return (await job.run()) * 10 + (await job.run());
}

function made(n: number): Job {
  return n % 2 === 0
    ? {
        async run() {
          return n;
        },
      }
    : {
        async run() {
          return 7;
        },
      };
}

export async function behind(n: number): Promise<number> {
  return (await twice(made(n | 0))) * 100 + (await twice(new Fixed()));
}
