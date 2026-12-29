// node --test tooling/gate/service-environment.test.ts
import assert from "node:assert/strict";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { test } from "node:test";
import { recordServiceEnvironment, serviceEnvironment, serviceEnvironmentFile } from "./service-environment.ts";
import { testScratch } from "./test-scratch.ts";

const INSTALLER = { PATH: "/usr/bin", HOME: "/home/u", CARGO_HOME: "/home/u/.cargo", RUSTUP_HOME: "/home/u/.rustup",
  JDK_HOME: "/opt/jdk", XDG_DATA_DIRS: "/usr/share", DBUS_SESSION_BUS_ADDRESS: "unix:path=/run/first", SECRET_TOKEN: "x" };

test("a service starts with the variables the installer recorded, whatever shell starts it", t => {
  const home = testScratch(t, "service-environment");
  const recorded = recordServiceEnvironment(home, INSTALLER);
  assert.equal("SECRET_TOKEN" in recorded, false, "only the gate's host capabilities are recorded");
  const shell = { PATH: "/agent/bin:/usr/bin", HOME: "/home/u", JAVA_HOME: "/agent/jdk", SSH_AUTH_SOCK: "/agent/ssh" };
  assert.deepEqual(serviceEnvironment(home, shell), recorded, "nothing of the starting shell is added or lost");
  assert.deepEqual(serviceEnvironment(home, { ...shell, DBUS_SESSION_BUS_ADDRESS: "unix:path=/run/second" }),
    { ...recorded, DBUS_SESSION_BUS_ADDRESS: "unix:path=/run/second" }, "the user manager is the starting session's");
});

test("without a record the starting shell's host variables serve, and a damaged record is refused", t => {
  const home = testScratch(t, "service-environment-none");
  const shell = serviceEnvironment(home, INSTALLER);
  assert.equal(shell.JDK_HOME, "/opt/jdk");
  assert.equal("SECRET_TOKEN" in shell, false);
  mkdirSync(dirname(serviceEnvironmentFile(home)), { recursive: true });
  for (const damaged of ['{"version":1}', '{"version":1,"variables":{"PATH":1}}', "null"]) {
    writeFileSync(serviceEnvironmentFile(home), damaged);
    assert.throws(() => serviceEnvironment(home, INSTALLER), /holds no recorded variables; run .*unit\.ts --install/);
  }
});
