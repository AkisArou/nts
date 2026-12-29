// node --test tooling/gate/service-environment.test.ts
import assert from "node:assert/strict";
import { writeFileSync } from "node:fs";
import { test } from "node:test";
import { adoptServiceEnvironment, recordServiceEnvironment, serviceEnvironmentFile } from "./service-environment.ts";
import { testScratch } from "./test-scratch.ts";

const INSTALLER = { PATH: "/usr/bin", HOME: "/home/u", CARGO_HOME: "/home/u/.cargo", RUSTUP_HOME: "/home/u/.rustup",
  JDK_HOME: "/opt/jdk", XDG_DATA_DIRS: "/usr/share", DBUS_SESSION_BUS_ADDRESS: "unix:path=/run/first", SECRET_TOKEN: "x" };

const adopted = (home: string, starter: NodeJS.ProcessEnv) => {
  const env = { ...starter };
  adoptServiceEnvironment(home, env);
  return env;
};

test("a service runs with exactly the recorded host variables, whatever started it", t => {
  const home = testScratch(t, "service-environment");
  const recorded = recordServiceEnvironment(home, INSTALLER);
  assert.equal("SECRET_TOKEN" in recorded, false, "only the gate's host capabilities are recorded");
  const { JDK_HOME: _, XDG_DATA_DIRS: __, ...lacking } = INSTALLER;
  for (const [starter, env] of Object.entries({
    "lacks recorded variables": lacking,
    "holds another value": { ...INSTALLER, JDK_HOME: "/agent/jdk", PATH: "/agent/bin:/usr/bin" },
    "holds a host variable the record lacks": { ...INSTALLER, JAVA_HOME: "/agent/jdk", SSH_AUTH_SOCK: "/agent/ssh" },
  })) assert.deepEqual(adopted(home, { ...env, SECRET_TOKEN: "x" }), { ...recorded, SECRET_TOKEN: "x" }, `a starter that ${starter}`);
  assert.deepEqual(adopted(home, { ...lacking, DBUS_SESSION_BUS_ADDRESS: "unix:path=/run/second", INVOCATION_ID: "7" }),
    { ...recorded, SECRET_TOKEN: "x", DBUS_SESSION_BUS_ADDRESS: "unix:path=/run/second", INVOCATION_ID: "7" },
    "the user manager and everything that is no host variable stay the starter's");
});

test("a missing or damaged record is refused by name, and the environment is left alone", t => {
  const home = testScratch(t, "service-environment-none"), file = serviceEnvironmentFile(home);
  const refused = (why: RegExp) => {
    const env = { ...INSTALLER };
    assert.throws(() => adoptServiceEnvironment(home, env), (error: Error) =>
      error.message.startsWith(file) && why.test(error.message) && /run node tooling\/full-check\/unit\.ts --install/.test(error.message));
    assert.deepEqual(env, INSTALLER);
  };
  refused(/cannot be read \(ENOENT/);
  for (const damaged of ['{"version":1}', '{"version":1,"variables":{"PATH":1}}', "null"]) {
    writeFileSync(file, damaged);
    refused(/holds no recorded variables/);
  }
  writeFileSync(file, "{");
  refused(/cannot be read/);
});
