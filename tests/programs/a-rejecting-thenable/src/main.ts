// No authored callbacks take arguments. The resolving functions still take one.
class Value {
  then(_resolve: (value: number) => void, reject: (reason: string) => void): void {
    reject("thenable rejection");
  }
}

async function run(): Promise<void> {
  try {
    await new Value();
  } catch (error) {
    console.log("caught " + String(error));
  }
}

void run();
