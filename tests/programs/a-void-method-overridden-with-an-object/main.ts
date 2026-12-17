// A `void` method overridden by methods returning objects, each override
// narrowing the one before. A call through the base discards the result; a
// call through an override reads its fields. On the JVM each override needs a
// bridge to the base's descriptor, and the slot carries the widest object.

class Animal {
  legs = 4;
}

class Dog extends Animal {
  name = "rex";
}

class Keeper {
  last = 0;

  feed(mark: number): void {
    this.last = mark;
  }

  run(mark: number): number {
    this.feed(mark);
    return this.last;
  }
}

class AnimalKeeper extends Keeper {
  feed(mark: number): Animal {
    this.last = mark + 1;
    const animal = new Animal();
    animal.legs = mark;
    return animal;
  }
}

class DogKeeper extends AnimalKeeper {
  feed(mark: number): Dog {
    this.last = mark + 2;
    const dog = new Dog();
    dog.legs = mark * 2;
    return dog;
  }
}

export function objects(mark: number): number {
  let total = 0;
  for (const keeper of [new Keeper(), new AnimalKeeper(), new DogKeeper()] as Keeper[]) {
    total = total * 3 + keeper.run(mark);
  }
  for (const keeper of [new AnimalKeeper(), new DogKeeper()]) {
    total = total * 3 + keeper.feed(mark).legs;
  }
  const dog = new DogKeeper().feed(mark);
  return total * 3 + dog.legs + dog.name.length;
}
