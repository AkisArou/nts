export function caught() {
  const receiver = {
    toString() { throw "intostring"; },
    charCodeAt: String.prototype.charCodeAt,
  };
  try {
    receiver.charCodeAt(0);
    return "returned";
  } catch (error) {
    return error === "intostring" ? "caught" : "unexpected";
  }
}
