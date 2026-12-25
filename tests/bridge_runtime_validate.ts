// Exercise the real bridge transport with a deterministic worker and clock.
import assert from "node:assert/strict";
import { create, toBinary } from "@bufbuild/protobuf";
import { WorkerEventSchema } from "../web/proto/snuffler_web_proto/bridge_pb.js";
import {
  BridgeMethod,
  type BridgeMethodId,
} from "../web/proto/snuffler_web_proto/bridge_methods.js";
import type { WorkerMessage, WorkerRequest } from "../web/worker_protocol.js";

class Clock {
  now = 0;
  nextId = 1;
  timers = new Map<number, { due: number; callback: () => void }>();

  setTimeout = (callback: () => void, delay: number): number => {
    const id = this.nextId++;
    this.timers.set(id, { due: this.now + delay, callback });
    return id;
  };

  clearTimeout = (id: number): void => {
    this.timers.delete(id);
  };

  advance(milliseconds: number): void {
    const end = this.now + milliseconds;
    for (;;) {
      const next = [...this.timers].sort((left, right) => left[1].due - right[1].due)[0];
      if (!next || next[1].due > end) break;
      const [id, timer] = next;
      this.timers.delete(id);
      this.now = timer.due;
      timer.callback();
    }
    this.now = end;
  }
}

class WorkerStub {
  static instances: WorkerStub[] = [];
  onmessage: ((event: MessageEvent<WorkerMessage>) => void) | null = null;
  onerror: ((event: { message: string }) => void) | null = null;
  onmessageerror: (() => void) | null = null;
  requests: WorkerRequest[] = [];
  terminated = false;
  readonly epoch: number;

  constructor(url: string) {
    this.epoch = Number(new URL(url).searchParams.get("epoch"));
    WorkerStub.instances.push(this);
  }

  postMessage(request: WorkerRequest): void {
    this.requests.push(request);
  }

  terminate(): void {
    this.terminated = true;
  }

  ready(): void {
    this.emit({
      type: "workerEvent",
      epoch: this.epoch,
      event: toBinary(
        WorkerEventSchema,
        create(WorkerEventSchema, {
          runtimeEpoch: this.epoch,
          event: { case: "runtimeInfo", value: { python: "test" } },
        })
      ),
    });
  }

  emit(message: WorkerMessage): void {
    this.onmessage?.({ data: message } as MessageEvent<WorkerMessage>);
  }

  reply(request: WorkerRequest): void {
    this.emit({ epoch: this.epoch, id: request.id, ok: true, result: new ArrayBuffer(0) });
  }
}

const clock = new Clock();
Object.assign(globalThis, {
  window: { setTimeout: clock.setTimeout, clearTimeout: clock.clearTimeout },
  document: { baseURI: "https://example.test/snuffler/" },
  Worker: WorkerStub,
});
// Import after installing the browser environment; the bridge captures the initial epoch.
const bridge: {
  call(method: BridgeMethodId, request: Uint8Array, jobId: bigint): Promise<unknown>;
  currentRuntimeEpoch(): number;
  restartRuntime(reason: string): number;
} = await import(new URL("../web/bridge.ts", import.meta.url).href);
const currentWorker = (): WorkerStub => {
  const worker = WorkerStub.instances.at(-1);
  assert.ok(worker);
  return worker;
};
let nextJobId = 1n;

{
  // Requests posted during a slow boot wait for it, and their replies settle them.
  const view = bridge.call(BridgeMethod.getView, new Uint8Array(), nextJobId++);
  const examples = bridge.call(BridgeMethod.listExamples, new Uint8Array(), nextJobId++);
  const worker = currentWorker();
  const epoch = bridge.currentRuntimeEpoch();
  clock.advance(40_000);
  assert.equal(bridge.currentRuntimeEpoch(), epoch);
  assert.equal(worker.terminated, false);
  worker.ready();
  for (const request of worker.requests) worker.reply(request);
  await Promise.all([view, examples]);
  assert.equal(clock.timers.size, 0, "a booted worker has no deadline left");
}

{
  // A view that waits behind a long job, or takes long itself, never costs the session.
  const worker = currentWorker();
  const epoch = bridge.currentRuntimeEpoch();
  const job = bridge.call(BridgeMethod.renderFigure, new Uint8Array(), nextJobId++);
  const view = bridge.call(BridgeMethod.getView, new Uint8Array(), nextJobId++);
  clock.advance(3_600_000);
  assert.equal(worker.terminated, false);
  assert.equal(bridge.currentRuntimeEpoch(), epoch);
  for (const request of worker.requests.slice(-2)) worker.reply(request);
  await Promise.all([job, view]);
  bridge.restartRuntime("next check");
}

{
  // A worker that never finishes booting is replaced after five minutes.
  const worker = currentWorker();
  const request = bridge.call(BridgeMethod.getView, new Uint8Array(), nextJobId++);
  const failure = assert.rejects(request, /timed out during boot/);
  clock.advance(299_999);
  assert.equal(worker.terminated, false);
  clock.advance(1);
  await failure;
  assert.equal(worker.terminated, true);
}

{
  // Messages already queued by a dying worker cannot settle its replacement's reused ids.
  const old = currentWorker();
  old.ready();
  let completions = 0;
  const first = bridge.call(BridgeMethod.getView, new Uint8Array(), nextJobId++);
  const second = bridge.call(BridgeMethod.listExamples, new Uint8Array(), nextJobId++);
  const firstFailure = assert.rejects(
    first.finally(() => {
      completions += 1;
    }),
    /injected crash/
  );
  const secondFailure = assert.rejects(
    second.finally(() => {
      completions += 1;
    }),
    /injected crash/
  );
  const handler = old.onmessage;
  assert.ok(handler);
  old.onerror?.({ message: "injected crash" });
  await Promise.all([firstFailure, secondFailure]);
  assert.equal(completions, 2);

  const replacement = currentWorker();
  let settled = false;
  const request = bridge.call(BridgeMethod.getView, new Uint8Array(), nextJobId++).then(() => {
    settled = true;
  });
  const pending = replacement.requests.at(-1);
  assert.ok(pending);
  handler({
    data: { epoch: old.epoch, id: pending.id, ok: true, result: new ArrayBuffer(0) },
  } as MessageEvent<WorkerMessage>);
  await Promise.resolve();
  assert.equal(settled, false);
  assert.equal(completions, 2);
  replacement.ready();
  replacement.reply(pending);
  await request;
  assert.equal(settled, true);
}

// The stub has no background worker; clear its remaining synthetic boot timer.
clock.timers.clear();
console.log("all bridge-runtime checks passed");
