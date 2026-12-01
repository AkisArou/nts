// The error stays in the frame. Its message is built at run time, so the
// frame still has a string reference to give back after the catch reads it.
export function frameMessage(n: number): number {
  try {
    throw new RangeError("frame-" + String(n));
  } catch (error) {
    if (error instanceof RangeError) {
      return error.message.length;
    }
    return -1;
  }
}
