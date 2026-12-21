// Open-loop business traffic for F1.1 A2.2. Credentials stay in memory.
const assert = require('node:assert/strict');
const { createHash, randomUUID } = require('node:crypto');
const { Agent, request } = require('node:https');
const { readFileSync, writeFileSync } = require('node:fs');
const { setTimeout: delay } = require('node:timers/promises');

const { pool, traceSocket, IDLE_MS, monitorLoop } = require('./enterprise-p0-transport.cjs');

const rates = [
  { operation: 'folders', every: 100, count: 1, target: 500 },
  { operation: 'quick', every: 100, count: 1, target: 500 },
  { operation: 'switch', every: 500, count: 1, target: 500 },
  { operation: 'api', every: 1000, count: 1, target: 500 },
  { operation: 'ask', every: 10000, count: 2, target: 5000 },
  { operation: 'download', every: 30000, count: 1, target: 5000 },
];

// At a step boundary the next step and recovery share their first 200 ms.
// Keep sending at the base rate while the last responses and browser data arrive.
// Only the two 100 ms lanes have multiple ticks in this interval.
const DECISION_MS = 200;
function plannedWorkload(labels, durationMs, rateQuarters = 4, sequence = new Map(), sharedStart = false) {
  const jobs = rates.flatMap(({ operation, every, count, target }) => {
    const events = [];
    let index = sequence.get(operation) ?? 0;
    const ticks = Math.ceil(durationMs * rateQuarters / (every * 4));
    for (let tick = 0; tick < ticks; tick++) {
      let at = Math.floor(tick * every * 4 / rateQuarters);
      if (sharedStart && every === 100) {
        // Keep the original number of slots, spread the rest across this same minute.
        at = tick < 3 ? tick * every
          : DECISION_MS + Math.floor((tick - 2) * (durationMs - DECISION_MS) / (ticks - 2));
      }
      for (let n = 0; n < count; n++, index++) {
        events.push({ operation, index, offset_ms: at, tenant: labels[index % labels.length], target });
      }
    }
    sequence.set(operation, index);
    return events;
  });
  return jobs.sort((left, right) => left.offset_ms - right.offset_ms);
}

// Diagnostic only. Recreate the original slots, including operation IDs and
// tenant rotation, without replaying saved credentials or payloads.
function incidentWorkload(labels) {
  assert.deepEqual(labels, ['A', 'B']);
  const sequence = new Map();
  plannedWorkload(labels, 60000, 4, sequence);
  plannedWorkload(labels, 60000, 5, sequence);
  const original = plannedWorkload(labels, 600000, 4, sequence);
  return [150000, 540000].flatMap((from, i) => original
    .filter(job => job.offset_ms >= from && job.offset_ms < from + 30000)
    .map(job => ({ ...job, recovery_ms: job.offset_ms, offset_ms: i * 30000 + job.offset_ms - from })));
}

async function selectNextWindow(previous, labels, sequence, steadySeconds, send, waitUntil) {
  const start = previous.end;
  let result;
  previous.done.then(value => { result = value; });
  // Preview with a private cursor. Commit the sequence only once, after choosing the rate.
  const prefix = plannedWorkload(labels, DECISION_MS + 1, 4, new Map(sequence));
  for (const job of prefix) {
    await waitUntil(start + job.offset_ms);
    send(job);
  }
  const known = result && result.decision_at <= start + DECISION_MS;
  const advance = known && result.all_met;
  const quarters = advance ? previous.rateQuarters + 1 : 4;
  const seconds = advance ? 60 : steadySeconds;
  const jobs = plannedWorkload(labels, seconds * 1000, quarters, sequence, advance);
  assert.deepEqual(jobs.slice(0, prefix.length), prefix);
  return { phase: advance ? 'step' : 'recovery', quarters, seconds, jobs: jobs.slice(prefix.length),
    reason: !known ? 'decision_timeout' : advance ? 'previous_passed' : 'previous_failed' };
}

function errorWith(code, status) {
  return Object.assign(new Error(code), { code, status });
}

function open(origin, route, agent, deadline, {headers = {}, data, trace} = {}) {
  const binary = Buffer.isBuffer(data);
  const body = binary || data === undefined ? data : JSON.stringify(data);
  return new Promise((resolve, reject) => {
    const remaining = deadline - Date.now();
    if (remaining <= 0) return reject(errorWith('not_sent_deadline'));
    const req = request(new URL(route, origin), {
      agent, method: body === undefined ? 'GET' : 'POST', signal: AbortSignal.timeout(remaining),
      headers: { ...headers, Origin: origin, ...(body === undefined ? {} : {
        'Content-Type': binary ? 'application/octet-stream' : 'application/json',
        'Content-Length': Buffer.byteLength(body),
      }) },
    }, resolve);
    if (trace) traceSocket(req, trace, 'client');
    req.once('error', reject);
    req.end(body);
  });
}

async function readBody(response) {
  const chunks = [];
  for await (const chunk of response) chunks.push(chunk);
  return Buffer.concat(chunks);
}

async function readAnswer(response, record, fixture, plannedAt) {
  let pending = '';
  let complete;
  response.setEncoding('utf8');
  for await (const text of response) {
    const frames = (pending + text).split('\n');
    pending = frames.pop();
    for (const line of frames) {
      if (!line.trim()) continue;
      const frame = JSON.parse(line);
      if (record.first_token_ms === undefined) {
        record.first_frame_ms ??= Date.now() - plannedAt;
        if (frame.tool) {
          const phase = frame.tool.finished ? 'tool_done_ms' : 'tool_start_ms';
          record[phase] ??= Date.now() - plannedAt;
        }
      }
      if ((frame.type === 'append' || frame.type === 'replace') && frame.text?.trim()
          && record.first_token_ms === undefined) record.first_token_ms = Date.now() - plannedAt;
      if (frame.type === 'error') {
        if (typeof frame.code === 'string' && /^[a-z_]+$/.test(frame.code)) record.answer_code = frame.code;
        throw errorWith('answer_error');
      }
      if (frame.type === 'complete') {
        if (complete) throw errorWith('duplicate_completion');
        complete = frame.value;
      }
    }
  }
  if (pending.trim() || !complete?.conversation_id || record.first_token_ms === undefined) {
    throw errorWith('incomplete_answer');
  }
  if (complete.turn.answer.trim() !== fixture.answer) throw errorWith('answer_mismatch');
  if (!complete.turn.citations?.length || !complete.turn.citations.every(citation =>
    citation.file_id === fixture.id && citation.revision === fixture.revision && citation.sha256 === fixture.sha256
  )) throw errorWith('citation_mismatch');
  record.conversation_id = complete.conversation_id;
}

async function execute(origin, agent, plan, resource, record, plannedAt, conversations) {
  const { operation } = plan;
  const { reader, switcher, file } = resource;
  const scoped = { Cookie: reader.cookie, 'X-Sag-Tenant': reader.tenant_id,
    'X-Sag-Scope': String(reader.scope_version) };
  let route;
  let input = { headers: scoped };
  if (operation === 'folders') {
    route = '/enterprise/folders';
  } else if (operation === 'quick') {
    route = '/enterprise/search';
    input.data = { query: file.term, mode: 'quick' };
  } else if (operation === 'switch') {
    if (switcher.pending) throw errorWith('previous_switch_in_flight');
    if (switcher.uncertain) throw errorWith('switch_outcome_unknown');
    switcher.pending = true;
    route = '/enterprise/switch';
    input = { headers: { Cookie: switcher.cookie },
      data: { tenant_id: switcher.tenant_id, scope_version: switcher.scope_version } };
  } else if (operation === 'api') {
    route = '/v1/search';
    input = { headers: { Authorization: 'Bearer ' + resource.api_key },
      data: { query: file.term, mode: 'fast' } };
  } else if (operation === 'ask') {
    route = '/enterprise/ask';
    input.data = { question: '请引用原文核对 ' + file.term + '，用例 ' + plan.index, conversation_id: null };
  } else if (operation === 'download') {
    route = '/enterprise/file/download?' + new URLSearchParams({ file_id: file.id, revision: file.revision });
  }
  if (['ask', 'api', 'download', 'quick', 'folders', 'switch'].includes(operation)) {
    record.transport = { id: randomUUID() };
    input.trace = record.transport;
    input.headers['X-Sag-Benchmark-Id'] = record.transport.id;
  }
  try {
    const response = await open(origin, route, agent, plannedAt + plan.target * 2, input);
    record.request_id = response.headers['x-request-id'];
    record.status = response.statusCode;
    if (record.transport) record.transport.client_headers_at = Date.now();
    if (operation === 'api') {
      const timing = response.headers['x-sag-test-a3-timing'];
      if (typeof timing === 'string') {
        record.server_timing_us = JSON.parse(timing);
      }
    }
    if (response.statusCode !== 200) {
      response.resume();
      if (operation === 'switch' && response.statusCode === 409) switcher.uncertain = true;
      throw errorWith('http_failure', response.statusCode);
    }
    if (operation === 'ask') {
      await readAnswer(response, record, file, plannedAt);
      if (conversations.has(record.conversation_id)) throw errorWith('duplicate_conversation');
      conversations.add(record.conversation_id);
    } else {
      const bytes = await readBody(response);
      if (operation === 'download') {
        if (createHash('sha256').update(bytes).digest('hex') !== file.sha256) throw errorWith('download_digest');
      } else {
        const result = JSON.parse(bytes);
        if (operation === 'folders' && !result.some(folder => folder.id === file.folder_id)) {
          throw errorWith('directory_mismatch');
        } else if (operation === 'quick' &&
          !result.hits.some(hit => (hit.file_id ?? hit.resource_id) === file.id
            && hit.candidate?.content?.includes(file.term))) {
          throw errorWith('search_mismatch');
        } else if (operation === 'api' &&
          !(result.results ?? []).some(hit => hit.content?.includes(file.term))) {
          throw errorWith('api_search_mismatch');
        } else if (operation === 'switch') {
          if (result.tenant_id !== switcher.tenant_id || result.scope_version !== switcher.scope_version + 1) {
            throw errorWith('switch_scope_mismatch');
          }
          switcher.scope_version = result.scope_version;
        }
      }
    }
  } catch (error) {
    if (operation === 'switch' && ![401, 403, 429].includes(error.status)) switcher.uncertain = true;
    throw error;
  } finally {
    if (operation === 'switch') switcher.pending = false;
  }
}

function distribution(values) {
  const sorted = [...values].sort((a, b) => a - b);
  const nth = p => sorted[Math.ceil(sorted.length * p) - 1] ?? null;
  return { samples: sorted.length, p50_ms: nth(0.5), p95_ms: nth(0.95), p99_ms: nth(0.99),
    max_ms: sorted.at(-1) ?? null };
}

// F1.1 A3: rate tolerances never excuse incorrect data, even in overload.
function integrityFailure(row) {
  return row.error?.endsWith('_mismatch') || row.error === 'download_digest'
    || row.error === 'duplicate_conversation' || row.error === 'duplicate_completion'
    || row.error === 'SQLITE_BUSY' || row.answer_code === 'sqlite_busy';
}

function verdict(windows, records, loadReduction, inconclusiveRamp) {
  const last = windows.at(-1);
  const integrityMet = !records.some(integrityFailure);
  const allMet = integrityMet && last.all_met && (!loadReduction || (
    last.phase === 'recovery' && !inconclusiveRamp && windows.every(w => w.evidence_complete)
  ));
  return { integrityMet, allMet };
}

function summarize(jobs) {
  const groups = {};
  for (const job of jobs) {
    const tenants = groups[job.tenant] ??= {};
    (tenants[job.operation] ??= []).push(job);
  }
  return Object.fromEntries(Object.entries(groups).map(([tenant, operations]) => [
    tenant, Object.fromEntries(Object.entries(operations).map(([operation, list]) => {
      const target = rates.find(item => item.operation === operation).target;
      const successes = list.filter(job => job.ok);
      const expected = distribution(successes.map(job => job.elapsed_ms));
      const first = distribution(successes.flatMap(job =>
        job.first_token_ms === undefined ? [] : [job.first_token_ms]));
      const meets = (metric, threshold) => metric.samples > 0 &&
        (metric.samples < 100 ? metric.max_ms : metric.p95_ms) <= threshold;
      const failures = list.length - successes.length;
      return [operation, { planned: list.length, completed: successes.length, failed: failures,
        elapsed: expected, ...(operation === 'ask' ? { first_token: first } : {}),
        absolute_met: !list.some(integrityFailure) && failures / list.length < 0.001
          && meets(expected, target)
          && (operation !== 'ask' || meets(first, 1000)) }];
    })),
  ]));
}

function summarizeApiControl(records) {
  const samples = records.filter(row => row.operation === 'api' && row.ok);
  if (!samples.some(row => row.server_timing_us)) return null;
  const byTenant = {};
  for (const row of samples) {
    const tenant = byTenant[row.tenant] ??= { read: [], write: [], missing: 0 };
    const timing = row.server_timing_us;
    const valid = list => Array.isArray(list) && list.length > 0
      && list.every(value => Number.isSafeInteger(value) && value >= 0);
    if (!timing || !valid(timing.read_wait) || !valid(timing.read_held)
        || timing.read_wait.length !== timing.read_held.length
        || !['write_wait','transaction_begin','transaction_body','transaction_commit']
          .every(key => valid(timing[key]) && timing[key].length === 1)) {
      tenant.missing++;
      continue;
    }
    tenant.read.push(...timing.read_wait.map((wait, i) => (wait + timing.read_held[i]) / 1000));
    tenant.write.push((timing.write_wait[0] + timing.transaction_begin[0]
      + timing.transaction_body[0] + timing.transaction_commit[0]) / 1000);
  }
  return Object.fromEntries(Object.entries(byTenant).map(([name, tenant]) => {
    const read = distribution(tenant.read);
    const write = distribution(tenant.write);
    const meets = (metric, limit) => metric.samples > 0
      && (metric.samples < 100 ? metric.max_ms : metric.p95_ms) <= limit;
    return [name, { read, write, missing: tenant.missing,
      absolute_met: tenant.missing === 0 && meets(read, 50) && meets(write, 100) }];
  }));
}

async function reconcileSwitch(tenant, switcher, auxiliary, readSession) {
  if (!switcher.uncertain || switcher.pending || switcher.checking) return;
  switcher.checking = true;
  const prior = switcher.scope_version;
  const record = { tenant, started_at: Date.now(), prior_scope: prior };
  auxiliary.push(record);
  try {
    const response = await readSession();
    const session = JSON.parse(await readBody(response));
    // A single timed-out switch either committed once or did not commit.
    if (response.statusCode !== 200 || session.tenant_id !== switcher.tenant_id
        || !Number.isSafeInteger(session.scope_version)
        || ![prior, prior + 1].includes(session.scope_version)) {
      throw errorWith('switch_scope_unknown');
    }
    record.confirmed_scope = session.scope_version;
    switcher.scope_version = session.scope_version;
    switcher.uncertain = false;
    record.ok = true;
  } catch (error) {
    record.error = error.code ?? error.name;
  } finally {
    record.finished_at = Date.now();
    switcher.checking = false;
  }
}

async function mixed({ origin, ca, helpers, start, steadySeconds, mixedReport, blocked, loadReduction, measureBrowser, incidentReplay = false }) {
  const address = new URL(origin);
  assert.equal(address.protocol, 'https:');
  const agent = pool(Agent, { ca: readFileSync(ca), maxSockets: 24, maxFreeSockets: 8 });
  const tenants = Object.keys(helpers).sort();
  const sequence = new Map();
  const conversations = new Set();
  const records = [];
  const windows = [];
  const clientGaps = [];
  const stopMonitor = monitorLoop(gap => clientGaps.push(gap));

  async function waitUntil(at) {
    const remaining = at - Date.now();
    if (!blocked && remaining > 0) await delay(remaining);
  }

  async function dispatchWindow(phase, startsAt, seconds, rateQuarters, previous) {
    const active = new Set();
    const batch = [];
    let peak = 0;
    function send(plan) {
      const plannedAt = startsAt + plan.offset_ms;
      const record = { operation: plan.operation, tenant: plan.tenant, index: plan.index, planned_at: plannedAt };
      if (loadReduction) record.phase = phase;
      if (incidentReplay) record.original_recovery_ms = plan.recovery_ms;
      batch.push(record);
      if (blocked) {
        record.error = 'required_pages_unavailable';
        return;
      }
      record.started_at = Date.now();
      const work = execute(origin, agent, plan, helpers[plan.tenant], record, plannedAt, conversations)
        .then(() => {
          record.elapsed_ms = Date.now() - plannedAt;
          if (record.elapsed_ms > plan.target * 2) record.error = 'deadline_exceeded';
          else record.ok = true;
        })
        .catch(error => {
          record.elapsed_ms = Date.now() - plannedAt;
          record.error = error.code ?? error.name;
          // Keep the failed slot. A read-only check may unblock future slots only.
          if (phase === 'recovery' && plan.operation === 'switch'
              && !['previous_switch_in_flight', 'switch_outcome_unknown'].includes(record.error)) {
            reconcile(plan.tenant);
          }
        })
        .finally(() => {
          if (loadReduction) record.finished_at = Date.now();
          active.delete(work);
        });
      active.add(work);
      peak = Math.max(peak, active.size);
    }
    let jobs, reason;
    if (previous) {
      const choice = await selectNextWindow(previous, tenants, sequence, steadySeconds, send, waitUntil);
      ({ phase, seconds, quarters: rateQuarters, jobs, reason } = choice);
      for (const row of batch) row.phase = phase;
    } else {
      if (incidentReplay) {
        assert.ok(!loadReduction && seconds === 60 && phase === 'mixed');
        jobs = incidentWorkload(tenants);
      } else {
        jobs = plannedWorkload(tenants, seconds * 1000, rateQuarters, sequence);
      }
    }
    for (const plan of jobs) {
      await waitUntil(startsAt + plan.offset_ms);
      send(plan);
    }
    const end = startsAt + seconds * 1000;
    if (loadReduction) await waitUntil(end);
    const pending = [...active];
    // Collect independent browser evidence in parallel with outstanding business requests.
    const done = (async () => {
      const [browser] = await Promise.all([
        loadReduction && !blocked ? measureBrowser(startsAt, end) : null, Promise.all(pending),
      ]);
      const lastCompletedAt = loadReduction
        ? batch.reduce((last, row) => Math.max(last, row.finished_at ?? startsAt), startsAt)
        : Date.now();
      const summary = summarize(batch);
      const operationsMet = Object.values(summary).every(operations =>
        Object.values(operations).every(operation => operation.absolute_met));
      const control = loadReduction ? summarizeApiControl(batch) : null;
      const evidenceComplete = !loadReduction || tenants.every(tenant =>
        browser?.[tenant] && control?.[tenant]?.missing === 0);
      const browserMet = !loadReduction || tenants.every(t => browser?.[t]?.diagnostic_checks_passed);
      const controlMet = !loadReduction || tenants.every(t => control?.[t]?.absolute_met);
      const window = { phase, rate: rateQuarters / 4, start: startsAt, end,
        decision_at: Date.now(), last_completed_at: lastCompletedAt, peak_in_flight: peak,
        pending_at_cutoff: pending.length, planned: batch.length,
        completed: batch.filter(row => row.ok).length, summary,
        evidence_complete: evidenceComplete, ...(reason && { transition: reason }),
        all_met: operationsMet && browserMet && controlMet && evidenceComplete,
        ...(browser && {browser}), ...(control && {api_control:control}) };
      if (loadReduction) {
        console.log(JSON.stringify({ phase, rate: window.rate, planned: window.planned, completed: window.completed,
          pending_at_cutoff: pending.length, all_met: window.all_met, browser_met: browserMet,
          control_met: controlMet, decision_delay_ms: window.decision_at - end }));
      }
      return window;
    })();
    records.push(...batch);
    return {end, phase, rateQuarters, reason, done};
  }

  const auxiliary = [];
  const checks = new Set();
  function reconcile(tenant) {
    const switcher = helpers[tenant].switcher;
    if (!switcher.uncertain || switcher.pending || switcher.checking) return;
    const check = reconcileSwitch(tenant, switcher, auxiliary, () =>
      open(origin, '/enterprise/session', agent, Date.now() + 1000,
        { headers: { Cookie: switcher.cookie } }))
      .finally(() => checks.delete(check));
    checks.add(check);
  }

  let inconclusiveRamp = false;
  try {
    if (loadReduction) {
      const baseline = await dispatchWindow('baseline', start, 60, 4);
      windows.push(await baseline.done);
      if (windows[0].all_met) {
        let step = await dispatchWindow('step', Date.now() + 20, 60, 5);
        while (true) {
          const atLimit = step.rateQuarters === 8;
          const refresh = step.done.then(result => {
            if (atLimit || !result.all_met) tenants.forEach(reconcile);
          });
          // No clock reset: the next window starts at the previous scheduled end.
          const next = await dispatchWindow(atLimit ? 'recovery' : 'transition',
            step.end, steadySeconds, 4, atLimit ? undefined : step);
          const phase = await step.done;
          await refresh;
          windows.push(phase);
          if (next.phase === 'recovery') {
            inconclusiveRamp = next.reason === 'decision_timeout' && phase.all_met;
            windows.push(await next.done);
            break;
          }
          step = next;
        }
      }
    } else {
      const window = await dispatchWindow('mixed', start, steadySeconds, 4);
      windows.push(await window.done);
    }
  } finally {
    await Promise.all(checks);
    stopMonitor();
    agent.destroy();
  }
  const last = windows.at(-1);
  const peakInFlight = Math.max(...windows.map(window => window.peak_in_flight));
  const { integrityMet, allMet } = verdict(windows, records, loadReduction, inconclusiveRamp);
  const result = { client_loop_gaps: clientGaps, idle_socket_limit_ms: IDLE_MS, workload: incidentReplay ? 'incident-replay' : loadReduction ? 'A2.6' : 'A2.2', start, steady_seconds: steadySeconds,
    blocked, peak_in_flight: peakInFlight, summary: last.summary, all_met: allMet,
    last_completed_at: last.last_completed_at, integrity_met: integrityMet,
    ...(loadReduction && { decision_budget_ms: DECISION_MS, windows, auxiliary, inconclusive_ramp: inconclusiveRamp }),
    requests: records };
  writeFileSync(mixedReport, JSON.stringify(result, null, 2) + '\n', { flag: 'wx', mode: 0o600 });
  return { planned: records.length, completed: records.filter(row => row.ok).length, blocked, all_met: allMet,
    peak_in_flight: peakInFlight, ...(loadReduction && { end: blocked ? start : last.end }), report: mixedReport };
}

module.exports = { summarize, verdict, incidentWorkload, selectNextWindow, summarizeApiControl, execute, reconcileSwitch, mixed, plannedWorkload, open, readBody };
