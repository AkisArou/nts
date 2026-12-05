const NO_TASK = null;

class TaskControlBlock {
  declare identity: number;

  constructor(identity: number) {
    this.identity = identity;
  }
}

class Scheduler {
  declare taskList: TaskControlBlock | null;

  constructor() {
    this.taskList = NO_TASK;
  }

  identity(): number {
    return this.taskList === null ? 1 : this.taskList.identity;
  }
}

export function work(_seed: number): number {
  return new Scheduler().identity();
}
