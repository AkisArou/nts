// expect: NTS1001 a static member of a class held in a value, where one class it may be is evaluated more than once
//
// `Left` and `Right` are made again by every call, so no name stands for either
// and a value that may hold both cannot be compared with them. The control
// holds one such class among others, and is what is left when it is none of them.
class Side {
  static kind(): string {
    return "side";
  }
}
function ask(side: typeof Side): string {
  return side.kind();
}
export function two(n: number): string {
  class Left extends Side {
    static override kind(): string {
      return "left";
    }
  }
  class Right extends Side {
    static override kind(): string {
      return "right";
    }
  }
  return ask(Left) + ask(Right) + n;
}

class Edge {
  static cut(): string {
    return "edge";
  }
}
function askOne(edge: typeof Edge): string {
  return edge.cut();
}
export function one(n: number): string {
  class Sharp extends Edge {
    static override cut(): string {
      return "sharp";
    }
  }
  return askOne(Sharp) + askOne(Edge) + n;
}
