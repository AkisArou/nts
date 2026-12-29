// An interval is armed again once its callback has returned, as node does: a
// timeout the callback starts for the same delay is due first.
//
// The control only counts an interval's turns.

export async function control(): Promise<string> {
  return await new Promise<string>((resolve) => {
    let timer: ReturnType<typeof setInterval> | undefined;
    let turns = 0;
    timer = setInterval(() => {
      turns += 1;
      if (turns === 3) {
        clearInterval(timer);
        resolve(`turns ${turns}`);
      }
    }, 1);
  });
}

export async function startsATimeout(): Promise<string> {
  return await new Promise<string>((resolve) => {
    let timer: ReturnType<typeof setInterval> | undefined;
    let order = "";
    let turns = 0;
    timer = setInterval(() => {
      order += "interval ";
      turns += 1;
      if (turns === 3) {
        clearInterval(timer);
        resolve(order);
        return;
      }
      setTimeout(() => {
        order += "timeout ";
      }, 5);
    }, 5);
  });
}

export async function clearsItself(): Promise<string> {
  return await new Promise<string>((resolve) => {
    let timer: ReturnType<typeof setInterval> | undefined;
    let turns = 0;
    timer = setInterval(() => {
      turns += 1;
      clearInterval(timer);
      setTimeout(() => {
        resolve(`cleared after ${turns}`);
      }, 5);
    }, 1);
  });
}

async function all(): Promise<void> {
  console.log(await control());
  console.log(await startsATimeout());
  console.log(await clearsItself());
}

void all();
