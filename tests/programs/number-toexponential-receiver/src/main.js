var savedMethod = Number.prototype.toExponential;

/** @param {number} value @param {boolean} valid */
export function receiver(value, valid) {
  try {
    return savedMethod.call(valid ? value : "1", 2);
  } catch (error) {
    return error instanceof TypeError ? error.message : "unexpected error";
  }
}

/** @param {number} value */
export function direct(value) {
  return value.toExponential(2);
}

class Width {
  converted = false;

  valueOf() {
    this.converted = true;
    console.log("convert width");
    return 2;
  }
}

/** @param {number} value @param {boolean} valid */
export function receiverBeforeConversion(value, valid) {
  const method = Number.prototype.toExponential;
  const width = new Width();
  try {
    const result = method.call(valid ? value : "1", width);
    return result + ":" + width.converted;
  } catch (error) {
    return error instanceof TypeError ? error.message + ":" + width.converted : "unexpected error";
  }
}

export function metadata() {
  const method = Number.prototype.toExponential;
  return typeof method + ":" + method.name + ":" + method.length;
}

export function construct() {
  const method = Number.prototype.toExponential;
  try {
    new method();
  } catch (error) {
    return error instanceof TypeError;
  }
  return false;
}

/** @param {number} value @param {boolean} valid */
export function applied(value, valid) {
  const method = Number.prototype.toExponential;
  try {
    return method.apply(valid ? value : "1", [2]);
  } catch (error) {
    return error instanceof TypeError ? error.message : "unexpected error";
  }
}

/** @param {number} value @param {boolean} valid */
function invoke(value, valid) {
  const method = Number.prototype.toExponential;
  return method.call(valid ? value : "1", 2);
}

/** @param {number} value @param {boolean} valid */
export function catchesThroughCaller(value, valid) {
  try {
    return invoke(value, valid);
  } catch (error) {
    return error instanceof TypeError ? error.message : "unexpected error";
  }
}

/** @param {number} value */
export function detached(value) {
  const method = value.toExponential;
  try {
    return method(2);
  } catch (error) {
    return error instanceof TypeError ? error.message : "unexpected error";
  }
}

export function reflectiveConstruct() {
  const method = Number.prototype.toExponential;
  try {
    Reflect.construct(function () {}, [], method);
  } catch (error) {
    return error instanceof TypeError;
  }
  return false;
}
