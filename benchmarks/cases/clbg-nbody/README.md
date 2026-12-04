# Benchmarks Game n-body

The [n-body contract](https://benchmarksgame-team.pages.debian.net/benchmarksgame/description/nbody.html)
uses a simple symplectic integrator and prints the energy before and after the
requested number of steps. `expected-1000.txt` is the [published output file](https://benchmarksgame-team.pages.debian.net/benchmarksgame/download/nbody-output.txt),
including its final newline.

The complete published programs are in `upstream/`. They and the output
fixture are covered by the [Benchmarks Game licence](../LICENSE-benchmarks-game),
Copyright (c) 2004–2008 Brent Fulgham and 2005–2025 Isaac Gouy.

- [Node.js #6](https://benchmarksgame-team.pages.debian.net/benchmarksgame/program/nbody-node-6.html)
  is transcribed in `case.ts` with a checked `Body` class and `Body[]`.
  Each call initializes the original five bodies, runs the same arithmetic
  in the same order, and returns both stdout lines in memory.
- [C++ #1](https://benchmarksgame-team.pages.debian.net/benchmarksgame/program/nbody-gpp-1.html)
  is included verbatim by `ref.cpp`, which supplies argv and hashes stdout.
- [Java #4](https://benchmarksgame-team.pages.debian.net/benchmarksgame/program/nbody-graalvmaot-4.html)
  supplies the unchanged `NBodySystem` and `Body` classes in `ref.java`.
  The adapter supplies the step count and hashes the two formatted lines.
