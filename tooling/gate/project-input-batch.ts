import {spawnSync} from 'node:child_process';
import {mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {createRequire} from 'node:module';
import {dirname, join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {deserialize, serialize} from 'node:v8';
import {isMainThread, Worker, workerData} from 'node:worker_threads';
import {runAsCommand} from '../differential/command-entry/main.ts';
import {captureToolchain, type Capture} from '../differential/oracle-toolchain.ts';
import type {DependencyCatalogTrust} from '../inputs/dependency-catalog.ts';
import {CorpusRegionEscape, type CorpusProjects} from './corpus-region.ts';
import {generatedProjectBase} from './generated-project.ts';
import type {ProjectRequest} from './project-discovery.ts';
import {projectInputOwner, type ProjectInputs} from './project-inputs.ts';

export type ProjectInputQuestion = {
  request: ProjectRequest;
  compiled: boolean;
  corpus?: CorpusProjects;
};
type Inputs = {
  source: string;
  dependencyCatalog: DependencyCatalogTrust | null;
  temporaryParent?: string;
};
type Failure = {
  name: string;
  message: string;
  fields: Record<string, string | number | boolean | null>;
  region: boolean;
  cause?: Failure;
  errors?: Failure[];
};
type Answer = {key: string} & ({value: ProjectInputs} | {failure: Failure});
type Job = {question: ProjectInputQuestion; file: string};
type Lane = Inputs & {jobs: Job[]};
type Batch = Lane & {slots: number};
type BatchReply = {failure: Failure | null};

const command = fileURLToPath(import.meta.url);
const questionKey = ({request, compiled, corpus}: ProjectInputQuestion) =>
  JSON.stringify([request, compiled, corpus ?? null]);

function failure(error: unknown, seen = new Set<Error>()): Failure {
  if (!(error instanceof Error) || seen.has(error)) {
    return {name: 'Error', message: String(error), fields: {}, region: false};
  }
  seen.add(error);
  const fields: Failure['fields'] = {};
  for (const [name, value] of Object.entries(error)) {
    if (value === null || typeof value === 'string' || typeof value === 'number' || typeof value === 'boolean') fields[name] = value;
  }
  return {
    name: error.name, message: error.message, fields, region: error instanceof CorpusRegionEscape,
    ...(error.cause === undefined ? {} : {cause: failure(error.cause, seen)}),
    ...(error instanceof AggregateError ? {errors: error.errors.map(value => failure(value, seen))} : {}),
  };
}

function restore(problem: Failure): Error {
  const options = problem.cause === undefined ? undefined : {cause: restore(problem.cause)};
  const error = problem.errors === undefined
    ? new Error(problem.message, options)
    : new AggregateError(problem.errors.map(restore), problem.message, options);
  if (problem.region) Object.setPrototypeOf(error, CorpusRegionEscape.prototype);
  return Object.assign(error, problem.fields, {name: problem.name});
}

function runLane({source, dependencyCatalog, temporaryParent, jobs}: Lane): void {
  const require = createRequire(import.meta.url);
  let toolchain: Capture | undefined;
  const installed = () => toolchain ??= captureToolchain(dirname(require.resolve('typescript/package.json')));
  const owner = projectInputOwner(source, installed, temporaryParent, dependencyCatalog);
  try {
    for (const {question, file} of jobs) {
      const {request, compiled, corpus} = question;
      const key = questionKey(question);
      let answer: Answer;
      try {
        answer = {key, value: owner.read([request], compiled, false, corpus)};
      } catch (error) {
        answer = {key, failure: failure(error)};
      }
      writeFileSync(file, serialize(answer), {flag: 'wx', mode: 0o600});
    }
  } finally { owner.close(); }
}

async function runBatch({slots, jobs, ...inputs}: Batch): Promise<void> {
  const lanes = Array.from({length: Math.min(slots, jobs.length)}, (): Job[] => []);
  for (const [index, job] of jobs.entries()) lanes[index % lanes.length]!.push(job);
  const results = await Promise.allSettled(lanes.map(jobs => new Promise<void>((resolve, reject) => {
    const worker = new Worker(new URL('./project-input-batch.ts', import.meta.url), {workerData: {projectInputLane: true, ...inputs, jobs}});
    let problem: unknown;
    worker.on('error', error => { problem = error; });
    worker.once('exit', status => {
      if (problem) reject(problem);
      else if (status !== 0) reject(Error('project input worker exited '+ status));
      else resolve();
    });
  })));
  const failures = results.flatMap(result => result.status === 'rejected' ? [result.reason] : []);
  if (failures.length) throw new AggregateError(failures, 'project input workers failed');
}

/** Reuse physical Program answers within one validated selector graph. The
 * module walk still owns the reader, namespace, ordering and publication of
 * each answer. A lane never publishes graph facts or decides which question
 * fails selection first. */
export function projectInputBatch(inputs: Inputs, slots?: number) {
  if (slots !== undefined && (!Number.isSafeInteger(slots) || slots < 1)) throw Error('project input batch needs granted slots');
  const values = new Map<string, ProjectInputs>(), files = new Map<string, string>(), directories: string[] = [];
  const parallel = slots !== undefined && slots > 1;
  return {
    parallel,
    prepare(questions: readonly ProjectInputQuestion[]): void {
      if (!parallel) return;
      const needed = new Map<string, ProjectInputQuestion>();
      for (const question of questions) {
        const key = questionKey(question);
        if (!values.has(key) && !files.has(key)) needed.set(key, question);
      }
      if (needed.size < 2) return;
      const parent = inputs.temporaryParent ?? generatedProjectBase();
      mkdirSync(parent, {recursive: true});
      const directory = mkdtempSync(join(parent, 'project-input-batch-'));
      directories.push(directory);
      const jobs: Job[] = [];
      for (const question of needed.values()) {
        const file = join(directory, jobs.length + '.bin');
        jobs.push({question, file});
      }
      // The batch and its SDK processes inherit the step's scope. The runner
      // discounts CPU lost to other jobs and drains the scope at its bound.
      const reply = spawnSync(process.execPath, [command], {cwd: inputs.source, encoding: 'utf8',
        input: JSON.stringify({...inputs, slots, jobs} satisfies Batch), maxBuffer: 16 * 1024 * 1024});
      if (reply.error) throw reply.error;
      if (reply.status !== 0) throw Error(`project input population exited ${reply.signal ?? reply.status}: ${reply.stderr.trim()}`);
      const {failure: problem} = JSON.parse(reply.stdout) as BatchReply;
      if (problem) throw restore(problem);
      for (const {question, file} of jobs) files.set(questionKey(question), file);
    },
    read(question: ProjectInputQuestion, inline: () => ProjectInputs): ProjectInputs {
      const key = questionKey(question), previous = values.get(key);
      if (previous) return previous;
      const file = files.get(key);
      let value: ProjectInputs;
      if (file) {
        const answer = deserialize(readFileSync(file)) as Answer;
        if (answer.key !== key) throw Error('project input batch answer has the wrong request: ' + question.request.path);
        files.delete(key);
        rmSync(file);
        if ('failure' in answer) throw restore(answer.failure);
        value = answer.value;
      } else value = inline();
      values.set(key, value);
      return value;
    },
    close(): void {
      values.clear();
      files.clear();
      const failures: unknown[] = [];
      for (const directory of directories.splice(0)) {
        try { rmSync(directory, {recursive: true}); }
        catch (error) { failures.push(error); }
      }
      if (failures.length) throw new AggregateError(failures, 'project input batch cleanup failed');
    },
  };
}

export type ProjectInputBatch = ReturnType<typeof projectInputBatch>;

if (!isMainThread && workerData?.projectInputLane === true) runLane(workerData as Lane);
if (isMainThread) runAsCommand(import.meta.url, async () => {
  const request = JSON.parse(readFileSync(0, 'utf8')) as Batch;
  // The caller owns the step receipt. Return worker errors over the pipe so
  // a reply write can report its errno even when its filesystem is full.
  let reply: BatchReply;
  try {
    await runBatch(request);
    reply = {failure: null};
  } catch (error) {
    reply = {failure: failure(error)};
  }
  process.stdout.write(JSON.stringify(reply));
});
