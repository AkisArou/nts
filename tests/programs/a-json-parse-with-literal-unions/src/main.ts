interface Settings {
  direction: "up" | "down";
  count: 1 | 2;
  active: true;
}

// The same member kinds with and without a restricted set of values.
interface Control {
  direction: string;
  count: number;
  active: boolean;
}

export function settings(n: number): string {
  const text = n < 0
    ? '{"direction":"up","count":1,"active":true}'
    : '{"direction":"d\\u006fwn","count":2,"active":true}';
  const settings: Settings = JSON.parse(text);
  const control: Control = JSON.parse(text);
  return settings.direction + settings.count + settings.active
    + "/" + control.direction + control.count + control.active;
}
