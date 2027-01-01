// An `any` answered from an `async` function settles its promise at the type the
// function declares, with no cast written: the dictionary an open member holds
// was read as a `User`'s fields. The settlement stops the program by name.
//
// The control is the same function over a member whose type the parse read.
interface User {
  id: number;
  name: string;
}
interface Open {
  data: any;
}
interface Typed {
  data: User;
}
async function known(body: string): Promise<User> {
  const reply: Typed = JSON.parse(body);
  return reply.data;
}
async function untyped(body: string): Promise<User> {
  const reply: Open = JSON.parse(body);
  return reply.data;
}
const TEXT = '{"data":{"id":7,"name":"Ann"}}';
known(TEXT)
  .then((user) => {
    observe("7 Ann", user.id + " " + user.name);
    return untyped(TEXT);
  })
  .then((user) => {
    observe("7 Ann", user.id + " " + user.name);
    done();
  });
