class Plain extends Error {
  override name = "Plain";
}

function print(error: Error, route: number): string {
  if (route === 0) return String(error);
  if (route === 1) return `${error}`;
  if (route === 2) return error + "";
  if (route === 3) return [error].join();
  if (route === 4) return [error].toString();
  return String(error);
}

export function plainFields(route: number): string {
  return print(new Plain("stored"), route);
}

export function plainEmptyMessage(route: number): string {
  return print(new Plain(), route);
}

console.log(String(new Plain("stored")));
