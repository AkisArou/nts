// A handler for a `User`, held as one for `any`, is called with whatever a
// message carries: the dictionary its open member holds was read as a `User`'s
// fields. The call stops the program by name.
//
// The controls are an object the program made, and a handler that reads nothing
// of what it is given.
interface User {
  id: number;
  name: string;
}
interface Message {
  type: string;
  payload: any;
}
let heard = "";
let calls = 0;
const handlers: { [type: string]: (payload: any) => void } = {};
handlers["user"] = (user: User) => {
  heard = user.id + " " + user.name;
};
handlers["ping"] = (user: User) => {
  calls += 1;
};
const made: User = { id: 3, name: "Bo" };
handlers["user"](made);
observe("3 Bo", heard);
const message: Message = JSON.parse('{"type":"user","payload":{"id":7,"name":"Ann"}}');
handlers["ping"](message.payload);
observe("1", String(calls));
handlers[message.type](message.payload);
observe("7 Ann", heard);
done();
