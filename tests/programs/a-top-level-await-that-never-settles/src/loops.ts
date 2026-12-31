console.log("loops");
setTimeout(() => console.log("timer"), 5);
for (;;) {
  await 0;
  await new Promise<void>(() => {});
}

export {};
