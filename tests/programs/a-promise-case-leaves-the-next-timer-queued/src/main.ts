export function answer(): Promise<number> {
  return new Promise<number>((resolve) => {
    setTimeout(() => {
      setTimeout(() => console.log("next timer"), 0);
      console.log("case timer");
      resolve(7);
    }, 5);
  });
}
