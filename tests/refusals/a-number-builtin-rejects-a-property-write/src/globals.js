export function globalBindingWrite() {
  parseFloat = () => 9;
  return parseFloat("11");
}

export function localBindingWrite() {
  let parseFloat = () => 11;
  parseFloat = () => 9;
  return parseFloat();
}
