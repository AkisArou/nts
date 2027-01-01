export function caught() {
  const receiver = {
    toString() { throw "intostring"; },
    charCodeAt: String.prototype.charCodeAt,
  };
  try {
    String.prototype.charCodeAt.call(receiver, 0);
    return "returned";
  } catch (error) {
    return error === "intostring" ? "caught" : "unexpected";
  }
}
