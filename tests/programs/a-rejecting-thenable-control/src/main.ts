// A real Promise rejects through the same catch around the await.
async function run(): Promise<void> {
  try {
    await Promise.reject<number>("thenable rejection");
  } catch (error) {
    console.log("caught " + String(error));
  }
}

void run();
