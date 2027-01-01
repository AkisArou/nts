enum Direction { Up = "up", Down = "down" }
enum Count { One = 1, Two }

interface Settings {
  direction: Direction;
  count: Count;
}

interface Control {
  direction: "up" | "down";
  count: 1 | 2;
}

export function settings(n: number): number {
  const text = n < 0 ? '{"direction":"up","count":1}' : '{"direction":"down","count":2}';
  const value: Settings = JSON.parse(text);
  const control: Control = JSON.parse(text);
  return (value.direction === Direction.Up ? 10 : 20) + value.count
    + (control.direction === "up" ? 30 : 40) + control.count;
}
