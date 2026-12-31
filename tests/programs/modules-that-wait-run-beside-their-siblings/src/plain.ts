console.log("plain");
Promise.resolve()
  .then(() => console.log("tick 1"))
  .then(() => console.log("tick 2"))
  .then(() => console.log("tick 3"))
  .then(() => console.log("tick 4"))
  .then(() => console.log("tick 5"));

export const plain = "p";
