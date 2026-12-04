# Octane Richards

[Richards at Octane commit 570ad1c](https://github.com/chromium/octane/blob/570ad1ccfe86e3eecba0636c8f932ac08edec517/richards.js) is vendored in
`upstream/richards.js` with its BSD-3-Clause header. `workload.js` embeds those
bytes unchanged between the shell registration adapter and the ES module
export. Each call to `runRichards` runs the original dispatcher and checks
2322 packet queues and 928 task holds. The row counts completed runs.
