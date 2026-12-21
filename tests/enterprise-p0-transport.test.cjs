const assert = require('node:assert/strict');
const { test } = require('node:test');
const { Agent, createServer, get } = require('node:http');
const { once } = require('node:events');
const { setTimeout: delay } = require('node:timers/promises');
const { pool, traceSocket, IDLE_MS } = require('./enterprise-p0-transport.cjs');

test('reuse a warm socket, retire an idle one, and keep a slow active response', async t => {
  let arrivals = 0;
  const server = createServer((_, response) => {
    if (++arrivals === 2) setTimeout(() => response.end('slow'), IDLE_MS + 200);
    else response.end('quick');
  });
  server.keepAliveTimeout = IDLE_MS * 3;
  const agent = pool(Agent, { maxSockets: 1 });
  t.after(() => { agent.destroy(); server.close(); });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  async function hit() {
    const trace = {};
    const req = get({ agent, host: '127.0.0.1', port: server.address().port,
      signal: AbortSignal.timeout(IDLE_MS * 3) });
    traceSocket(req, trace, 'client');
    const [response] = await once(req, 'response');
    response.resume();
    await once(response, 'end');
    return trace;
  }
  const first = await hit();
  const second = await hit();
  assert.equal(first.client_reused_socket, false);
  assert.equal(second.client_reused_socket, true);
  assert.equal(first.client_local_port, second.client_local_port);
  assert.ok(second.client_idle_ms >= 0 && second.client_idle_ms < IDLE_MS);
  assert.ok(second.client_request_finished_at);
  assert.equal(second.client_socket_timeout_at, undefined);
  await delay(IDLE_MS + 250);
  assert.ok(second.client_socket_timeout_at && second.client_socket_close_at);
  const third = await hit();
  assert.equal(third.client_reused_socket, false);
  assert.equal(arrivals, 3);
});

test('a reset on a reused HTTPS socket is reported once without retrying', async t => {
  const https = require('node:https');
  const { execFileSync } = require('node:child_process');
  const { mkdtempSync, readFileSync, rmSync } = require('node:fs');
  const { tmpdir } = require('node:os');
  const { join } = require('node:path');
  const { open } = require('./enterprise-p0-mixed.cjs');
  const dir = mkdtempSync(join(tmpdir(), 'sag-transport-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const key = join(dir, 'key.pem');
  const cert = join(dir, 'cert.pem');
  execFileSync('openssl', ['req', '-new', '-x509', '-newkey', 'rsa:2048', '-nodes',
    '-keyout', key, '-out', cert, '-days', '1', '-subj', '/CN=127.0.0.1',
    '-addext', 'subjectAltName=IP:127.0.0.1'], { stdio: 'pipe' });
  let arrivals = 0;
  const ca = readFileSync(cert);
  const agent = pool(https.Agent, { ca, maxSockets: 1 });
  const server = https.createServer({ key: readFileSync(key), cert: ca }, (req, res) => {
    if (++arrivals === 2) req.socket.destroy();
    else res.end('ok');
  });
  t.after(() => { agent.destroy(); server.close(); });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const origin = 'https://127.0.0.1:' + server.address().port;
  const hit = trace => open(origin, '/', agent, Date.now() + 3000, { trace });
  const first = {};
  const response = await hit(first);
  response.resume();
  await once(response, 'end');
  const second = {};
  await assert.rejects(hit(second), { code: 'ECONNRESET' });
  assert.equal(arrivals, 2);
  assert.ok(first.client_tcp_connected_at >= first.client_socket_assigned_at);
  assert.ok(first.client_tls_ready_at >= first.client_tcp_connected_at);
  assert.equal(second.client_tls_ready_at, undefined);
  assert.equal(second.client_reused_socket, true);
  assert.equal(second.client_local_port, first.client_local_port);
  assert.ok(second.client_request_finished_at);
  assert.equal(first.client_socket_end_at, undefined);
});

const { reconcileSwitch, plannedWorkload } = require('./enterprise-p0-mixed.cjs');
const { Readable } = require('node:stream');

function sessionReply(tenant_id, scope_version, statusCode = 200) {
  return Object.assign(Readable.from([Buffer.from(JSON.stringify({tenant_id, scope_version}))]), { statusCode });
}

test('a timed-out switch can only reconcile the same tenant at the old or next scope', async () => {
  for (const version of [7, 8]) {
    const state = { tenant_id: 'A', scope_version: 7, uncertain: true };
    const auxiliary = [];
    const check = () => reconcileSwitch('A', state, auxiliary, () => sessionReply('A', version));
    await Promise.all([check(), check()]);
    assert.equal(auxiliary.length, 1);
    assert.equal(auxiliary[0].ok, true);
    assert.equal(state.uncertain, false);
    assert.equal(state.scope_version, version);
    await check();
    assert.equal(auxiliary.length, 1);
  }
  assert.equal(plannedWorkload(['A','B'], 600000).length, 13940);
});

test('pending switches, invalid sessions and failed reads stay blocked', async () => {
  for (const reply of [() => sessionReply('B', 8), () => sessionReply('A', 6),
    () => sessionReply('A', 9), () => sessionReply('A', '8'), () => sessionReply('A', 8, 403),
    () => { throw new Error('session unavailable'); }]) {
    const state = { tenant_id: 'A', scope_version: 7, uncertain: true, pending: true };
    const auxiliary = [];
    await reconcileSwitch('A', state, auxiliary, reply);
    assert.equal(auxiliary.length, 0);
    state.pending = false;
    await reconcileSwitch('A', state, auxiliary, reply);
    assert.equal(state.uncertain, true);
    assert.equal(state.checking, false);
    assert.equal(state.scope_version, 7);
    assert.ok(auxiliary[0].error);
  }
});

test('a stalled worker reports elapsed time and stops sampling when closed', async () => {
  const { monitorLoop } = require('./enterprise-p0-transport.cjs');
  const gaps = [];
  const stop = monitorLoop(gap => gaps.push(gap), 10, 50);
  try {
    Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 120);
    await delay(30);
    assert.ok(gaps.some(g => g.elapsed_ms >= 100 && g.interval_ms === 10));
  } finally {
    stop();
  }
  const count = gaps.length;
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 100);
  await delay(30);
  assert.equal(gaps.length, count);
});

const { selectNextWindow, summarizeApiControl } = require('./enterprise-p0-mixed.cjs');

async function boundary(quarters, lag, passed) {
  const tenants = ['A', 'B'];
  const sequence = new Map();
  plannedWorkload(tenants, 60000, 4, sequence);
  for (let q = 5; q <= quarters; q++) plannedWorkload(tenants, 60000, q, sequence);
  const before = new Map(sequence);
  const end = 60000;
  let finish;
  const done = new Promise(resolve => { finish = resolve; });
  const sent = [];
  const choice = await selectNextWindow({ end, rateQuarters: quarters, done }, tenants,
    sequence, 600, job => {
      assert.deepEqual(sequence, before);
      sent.push(job);
    }, async at => {
      if (at >= end + lag) finish({ all_met: passed, decision_at: end + lag });
    });
  finish({ all_met: passed, decision_at: end + lag });
  const actual = sent.concat(choice.jobs);
  const expected = plannedWorkload(tenants, choice.seconds * 1000, choice.quarters, new Map(before));
  assert.deepEqual(sent, plannedWorkload(tenants, 201, 4, new Map(before)));
  for (const [lane, count] of before) {
    assert.equal(sequence.get(lane), count + expected.filter(job => job.operation === lane).length);
  }
  assert.ok(actual.every((j, i) => (!i || actual[i - 1].offset_ms <= j.offset_ms)
    && j.offset_ms >= 0 && j.offset_ms < choice.seconds * 1000));
  for (const lane of sequence.keys()) {
    const jobs = arr => arr.filter(job => job.operation === lane);
    const identity = ({ offset_ms, ...rest }) => rest;
    assert.deepEqual(jobs(actual).map(identity), jobs(expected).map(identity));
    if (lane !== 'folders' && lane !== 'quick') assert.deepEqual(jobs(actual), jobs(expected));
  }
  return { choice, actual, expected };
}

test('boundary replies can finish while traffic continues, with no lost slots or tenant changes', async () => {
  for (const [q, lag, count] of [[5, 117, 2091], [5, 168, 2091], [6, 140, 2441], [7, 200, 2788]]) {
    const { choice, actual } = await boundary(q, lag, true);
    assert.equal(choice.reason, 'previous_passed');
    assert.equal(choice.phase, 'step');
    assert.equal(choice.quarters, q + 1);
    assert.equal(choice.seconds, 60);
    assert.equal(actual.length, count);
  }
});

test('failure and late replies preserve the full original recovery schedule', async () => {
  for (const [lag, ok, reason] of [[1, false, 'previous_failed'], [200, false, 'previous_failed'],
    [201, true, 'decision_timeout'], [752, false, 'decision_timeout']]) {
    const { choice, actual, expected } = await boundary(5, lag, ok);
    assert.equal(choice.reason, reason);
    assert.equal(choice.phase, 'recovery');
    assert.equal(choice.quarters, 4);
    assert.equal(actual.length, 13940);
    assert.deepEqual(actual, expected);
  }
});

test('control metrics reject incomplete or malformed timing even with valid neighbours', () => {
  const timing = { read_wait: [1000, 0], read_held: [49000, 2000], write_wait: [0],
    transaction_begin: [1000], transaction_body: [98000], transaction_commit: [1000] };
  const row = (tenant, server_timing_us) => ({ operation: 'api', tenant, ok: true, server_timing_us });
  assert.equal(summarizeApiControl([row('A')]), null);
  for (const bad of [undefined, {}, {read_wait: []}, {read_held: [0]}, {write_wait: []},
    {write_wait: [0, 0]}, {transaction_begin: [-1]}, {transaction_body: ['1']},
    {transaction_commit: [null]}, {transaction_commit: [Infinity]}, {read_wait: [0, 1.1]}]) {
    const { A, B } = summarizeApiControl([row('A', timing), row('B', timing),
      row('B', bad && Object.keys(bad).length ? {...timing, ...bad} : bad)]);
    assert.equal(A.absolute_met, true);
    assert.equal(A.read.samples, 2);
    assert.equal(A.write.max_ms, 100);
    assert.equal(B.missing, 1);
    assert.equal(B.absolute_met, false);
  }
  for (const over of [{ read_held: [49001, 0] }, { write_wait: [1] }]) {
    const { A } = summarizeApiControl([row('A', timing), row('A', {...timing, ...over})]);
    assert.equal(A.missing, 0);
    assert.equal(A.absolute_met, false);
  }
});

test('local incident slices keep both original recovery timelines and operation numbers', () => {
  const { incidentWorkload } = require('./enterprise-p0-mixed.cjs');
  const jobs = incidentWorkload(['A', 'B']);
  // The old runs already consumed 135 API slots before entering recovery.
  // Read indices from the first slot of each saved slice, not a fresh run.
  const seeds = [
    { folders: 2850, quick: 2850, switch: 570, api: 285, ask: 58, download: 10 },
    { folders: 6750, quick: 6750, switch: 1350, api: 675, ask: 136, download: 23 },
  ];
  const slots = seeds.flatMap((seed, i) =>
    plannedWorkload(['A', 'B'], 30000, 4, new Map(Object.entries(seed))).map(job => ({
      ...job, offset_ms: i * 30000 + job.offset_ms,
      recovery_ms: [150000, 540000][i] + job.offset_ms,
    })));
  assert.equal(jobs.length, 1394);
  assert.deepEqual(jobs, slots);
  for (const [at, first, quick] of [[20000, 62, 3050], [40000, 138, 6850]]) {
    const slot = jobs.filter(j => j.offset_ms === at);
    assert.deepEqual(slot.filter(j => j.operation === 'ask').map(j => [j.tenant, j.index]),
      [['A', first], ['B', first + 1]]);
    assert.equal(slot.find(j => j.operation === 'quick').index, quick);
  }
  assert.throws(() => incidentWorkload(['A']));
});

test('even a single integrity error is fatal in standalone and ramp reports', () => {
  const { summarize, verdict } = require('./enterprise-p0-mixed.cjs');
  const rows = Array.from({ length: 3000 }, () =>
    ({ operation: 'quick', tenant: 'B', elapsed_ms: 47, ok: true }));
  const ready = { phase: 'recovery', all_met: true, evidence_complete: true };
  const standalone = [{ phase: 'mixed', all_met: true }];
  // An isolated transport failure stays within the allowed rate for this lane.
  rows[0] = { operation: 'quick', tenant: 'B', error: 'ECONNRESET', elapsed_ms: 7 };
  assert.equal(summarize(rows).B.quick.absolute_met, true);
  assert.deepEqual(verdict(standalone, rows, false, false), { integrityMet: true, allMet: true });
  for (const error of ['search_mismatch', 'api_search_mismatch', 'answer_mismatch',
    'citation_mismatch', 'directory_mismatch', 'switch_scope_mismatch', 'download_digest',
    'duplicate_conversation', 'duplicate_completion', 'SQLITE_BUSY']) {
    rows[0].error = error;
    const lane = summarize(rows).B.quick;
    assert.equal(lane.failed, 1);
    assert.equal(lane.absolute_met, false, error);
    const failed = { integrityMet: false, allMet: false };
    assert.deepEqual(verdict(standalone, rows, false, false), failed);
    assert.deepEqual(verdict([{ ...ready, phase: 'step', all_met: false }, ready], rows, true, false), failed);
  }
  rows[0].error = 'answer_error';
  rows[0].answer_code = 'sqlite_busy';
  assert.equal(verdict(standalone, rows, false, false).allMet, false);
  assert.equal(verdict([ready], [], true, true).allMet, false);
  assert.equal(verdict([{ ...ready, evidence_complete: false }], [], true, false).allMet, false);
  assert.equal(verdict([{ ...ready, phase: 'step' }], [], true, false).allMet, false);
});
