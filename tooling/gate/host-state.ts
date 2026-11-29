// An instrument fault whose evidence is the machine's own state: an
// unreachable user manager, a manager call ended by a signal, a cgroup the
// kernel did not realize. ToolingInstrumentError is also tooling's protocol
// and validation result; only this marker says the code under test is not
// what failed, so only it may hold a landing from inside a test.
export {HostStateError} from '../differential/command-entry/host-state.ts';
