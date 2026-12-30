// The wide separator passes the language limit in the join of 2,049 zeroes.
// The backend string-limit tests also build this project for 4,096 units,
// where its comma-separated text is one unit too long.
const viewTextLimit = 536870888;
const viewCount = 2049;

function fromErased(value: unknown): string {
  return String(value);
}

function convert(view: Float64Array, route: number): string {
  switch (route) {
    case 0: return String(view);
    case 1: return `${view}`;
    case 2: return view + "";
    case 3: return view.toString();
    case 4: return view.join();
    case 5: return view.join("💡".repeat(Math.ceil(viewTextLimit / 4096)));
    case 6: return [view].join();
    case 7: return fromErased(view);
    default: return fromErased(1);
  }
}

function viewTextForCount(count: number): string {
  const view = new Float64Array(count);
  const answers: string[] = [];
  for (let route = 0; route <= 8; route++) {
    try {
      answers.push(String(convert(view, route).length));
    } catch (error) {
      answers.push(error instanceof RangeError ? error.message : "unexpected exception");
    }
  }
  return answers.join(",");
}

export function viewTextRoutes(): string {
  return viewTextForCount(viewCount);
}
