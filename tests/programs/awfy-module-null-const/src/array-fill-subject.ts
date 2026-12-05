const NO_TASK = null;

class TaskControlBlock {
  declare identity: number;
}

class Scheduler {
  declare taskTable: (TaskControlBlock | null)[];

  constructor() {
    this.taskTable = new Array(6).fill(NO_TASK);
  }

  identity(): number {
    const task = this.taskTable[0];
    return task === null ? 1 : task.identity;
  }
}

export function work(_seed: number): number {
  return new Scheduler().identity();
}
