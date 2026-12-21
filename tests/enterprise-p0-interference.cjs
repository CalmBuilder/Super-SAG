// F1.1 A2.3 uploads use the same service and clock as the A2.2 workload.
const assert = require('node:assert/strict');
const { createHash, randomUUID } = require('node:crypto');
const { readFileSync, writeFileSync } = require('node:fs');
const { pool } = require('./enterprise-p0-transport.cjs');
const { Agent } = require('node:https');
const { setTimeout: delay } = require('node:timers/promises');
const { open, readBody } = require('./enterprise-p0-mixed.cjs');

const fileSize = 1024 * 1024;
const digest = bytes => createHash('sha256').update(bytes).digest('hex');

function fixtureBytes(kind, term, withParagraphs = false) {
  if (kind === 'txt') {
    const line = Buffer.from('F1.1 synthetic text for the concurrent indexing trial.\n');
    const bytes = Buffer.alloc(fileSize).fill(line);
    bytes.write(term + '\n');
    return bytes;
  }
  const content = withParagraphs ? [
    'BT /F1 24 Tf 60 720 Td (Synthetic service notes) Tj ET',
    'BT /F1 11 Tf 14 TL 60 670 Td (This is an ordinary paragraph of synthetic service notes.) Tj T*',
    `(The reference marker is ${term} for the full text check.) Tj T*`,
    '(The reader should find this reference in the converted document.) Tj ET',
    'BT /F1 11 Tf 14 TL 60 608 Td (A second paragraph records that all materials are synthetic.) Tj T*',
    '(No production sources or real credentials are used in this check.) Tj ET',
    '',
  ].join('\n') : `BT /F1 12 Tf 50 740 Td (${term} Synthetic PDF text layer.) Tj ET\n`;
  const objects = [
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>',
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
    `<< /Length ${content.length} >>\nstream\n${content}endstream`,
  ];
  const offsets = [];
  let header = '%PDF-1.4\n';
  for (const object of objects) {
    offsets.push(header.length);
    header += `${offsets.length} 0 obj\n${object}\nendobj\n`;
  }
  const tenDigits = value => String(value).padStart(10, '0');
  const tail = offset => 'xref\n0 6\n0000000000 65535 f \n'
    + offsets.map(value => `${tenDigits(value)} 00000 n \n`).join('')
    + `trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n${tenDigits(offset)}\n%%EOF\n`;
  const xref = fileSize - tail(0).length;
  return Buffer.concat([Buffer.from(header), Buffer.alloc(xref - header.length, 32), Buffer.from(tail(xref))]);
}

async function interference({ auditSample, origin, ca, writer, tenant, folder, runId, report, start, steadySeconds, drainSeconds, blocked }) {
  const address = new URL(origin);
  assert.equal(address.protocol, 'https:');
  const agent = pool(Agent, { ca: readFileSync(ca), maxSockets: 4 });
  const headers = { Cookie: writer.cookie, 'X-Sag-Tenant': writer.tenant_id,
    'X-Sag-Scope': String(writer.scope_version) };
  const end = start + steadySeconds * 1000;
  const deadline = end + drainSeconds * 1000;
  const requests = [];
  const lanes = { txt: {}, pdf: {} };

  async function request(route, until, data) {
    const response = await open(origin, '/enterprise/' + route, agent, until, { headers, data });
    if (response.statusCode !== 200) {
      const body = await readBody(response);
      let reason;
      try {
        reason = JSON.parse(body).error?.code;
      } catch {
        // The TLS terminator can return a plain-text 502.
      }
      const code = typeof reason === 'string' && /^[a-z_]+$/.test(reason) ? reason : 'http_failure';
      throw Object.assign(new Error(code), { code, status: response.statusCode });
    }
    return readBody(response);
  }

  async function workspace(until) {
    return JSON.parse(await request('workspace', until));
  }

  async function upload(record, term) {
    const bytes = fixtureBytes(record.kind, term, true);
    record.bytes = bytes.length;
    record.sha256 = digest(bytes);
    const target = { folder_id: folder, operation_id: record.operation_id, name: record.name };
    const route = 'upload?' + new URLSearchParams({ target: JSON.stringify(target) });
    record.started_at = Date.now();
    const file = JSON.parse(await request(route, record.planned_at + 10000, bytes));
    record.upload_ms = Date.now() - record.planned_at;
    assert.ok(file.id && file.revision >= 1);
    record.id = file.id;
    record.revision = file.revision;
    record.queue = [];
    while (Date.now() < deadline) {
      const state = await workspace(Math.min(Date.now() + 5000, deadline));
      const current = state.files.find(item => item.id === file.id);
      const conversion = state.status.conversion_states.find(item => item.source === file.id);
      const tasks = state.status.tasks.filter(task => task.files.includes(file.id)
        || task.conversions?.some(item => item.path === file.id));
      record.queue.push({ at: Date.now(), root: state.roots.find(root => root.path === folder)?.status,
        tasks: tasks.map(({ kind, stage }) => ({ kind, stage })), conversion: conversion?.status ?? null,
        indexed: Boolean(current?.indexed), converted: Boolean(current?.converted) });
      if (state.status.failed_documents?.some(item => item.path === file.id) || conversion?.error) {
        throw Object.assign(new Error('index failed'), { code: 'index_failed' });
      }
      if (current?.indexed && !tasks.length && (record.kind === 'txt' || current.converted && !conversion)) {
        assert.equal(current.sha256, record.sha256);
        assert.equal(current.revision, file.revision);
        break;
      }
      await delay(Math.min(1000, Math.max(0, deadline - Date.now())));
    }
    if (Date.now() >= deadline) throw Object.assign(new Error('index deadline'), { code: 'index_deadline' });
    record.indexed_at = Date.now();
    const search = JSON.parse(await request('search', Math.min(Date.now() + 5000, deadline), { query: term, mode: 'quick' }));
    record.search_hits_for_file = search.hits.filter(hit => (hit.file_id ?? hit.resource_id) === file.id).length;
    record.search_content_verified = search.hits.some(hit =>
      (hit.file_id ?? hit.resource_id) === file.id && hit.candidate?.content?.includes(term));
    const started = Date.now();
    const downloaded = await request('file/download?' + new URLSearchParams({ file_id: file.id,
      revision: file.revision }), Math.min(started + 10000, deadline));
    record.download_ms = Date.now() - started;
    assert.equal(digest(downloaded), record.sha256);
    record.download_sha256_verified = true;
    record.verified_at = Date.now();
    record.ok = record.search_content_verified && record.upload_ms <= 5000 && record.download_ms <= 5000;
    if (!record.ok) record.error = record.search_content_verified ? 'absolute_latency' : 'search_mismatch';
  }

  const exports = [];
  const pending = [];
  async function exportHistory(record) {
    const until = record.planned_at + 30000;
    const { ids_sha256, ...filters } = auditSample;
    const query = new URLSearchParams(filters);
    const page = JSON.parse(await request('audit?' + query, until));
    query.set('snapshot_id', page.snapshot_id);
    query.set('snapshot_max_id', page.snapshot_max_id);
    query.set('format', 'csv');
    const raw = await request('audit?' + query, until);
    const split = raw.lastIndexOf(10, raw.length - 2) + 1;
    const body = raw.subarray(0, split);
    assert.equal(raw.subarray(split).toString(), '#complete,5000,' + digest(body) + '\n');
    // These seeded records contain no commas or newlines in any field.
    const lines = body.toString().trimEnd().split('\n');
    assert.equal(lines.shift(), 'id,tenant_id,actor_type,actor_id,request_id,action,resource_id,result,created_at,stage');
    assert.equal(lines.length, 5000);
    assert(lines.every(line => line.split(',')[1] === writer.tenant_id));
    record.ids_sha256 = digest(lines.map(line => line.split(',')[0]).join(','));
    assert.equal(record.ids_sha256, ids_sha256);
    record.duration_ms = Date.now() - record.planned_at;
    record.ok = record.duration_ms <= 30000;
  }

  let finalQueue;
  try {
    for (let plannedAt = start, index = 0; plannedAt < end; plannedAt += 30000, index++) {
      if (!blocked && Date.now() < plannedAt) await delay(plannedAt - Date.now());
      if (auditSample && index % 2 === 0) {
        const entry = { planned_at: plannedAt, ok: false };
        exports.push(entry);
        if (blocked) entry.error = 'required_pages_unavailable';
        else pending.push(exportHistory(entry).catch(error => { entry.error = error.code ?? error.name; }));
      }
      for (const [kind, lane] of Object.entries(lanes)) {
        const term = `IngestProof${tenant}${kind.toUpperCase()}${index}ZX`;
        const name = `Interference-${tenant}-${runId}-${index}.${kind}`;
        const record = { kind, planned_at: plannedAt, name, term, operation_id: randomUUID() };
        requests.push(record);
        if (blocked || lane.active || lane.uncertain) {
          record.error = blocked ? 'required_pages_unavailable' : lane.active ? 'lane_busy' : 'prior_result_unknown';
          continue;
        }
        lane.active = upload(record, term).catch(error => {
          record.error = error.code ?? error.name;
          record.status = error.status;
          // A pre-publication scope rejection never started this file's index work.
          lane.uncertain = !record.indexed_at && (Boolean(record.id) || record.error !== 'scope_changed');
        }).finally(() => { lane.active = null; });
      }
    }
    await Promise.all([...pending, ...Object.values(lanes).map(lane => lane.active)]);
    if (!blocked) {
      await delay(Math.max(0, end - Date.now()));
      let clearedAt = null;
      const probeErrors = [];
      while (Date.now() < deadline) {
        try {
          const current = await workspace(Math.min(Date.now() + 5000, deadline));
          if (!current.status.tasks.some(task => task.path === folder)
              && !current.status.conversion_states.some(item => item.root === folder)) {
            clearedAt = Date.now();
            break;
          }
        } catch (error) {
          probeErrors.push({ at: Date.now(), error: error.code ?? error.name });
        }
        await delay(Math.min(1000, Math.max(0, deadline - Date.now())));
      }
      await delay(Math.max(0, deadline - Date.now()));
      try {
        const state = await workspace(Date.now() + 5000);
        finalQueue = { at: Date.now(), cleared_at: clearedAt, probe_errors: probeErrors,
          tasks: state.status.tasks.filter(task => task.path === folder).length,
          conversions: state.status.conversion_states.filter(item => item.root === folder).length,
          failures: state.status.failed_documents?.filter(item => item.root === folder).length ?? 0 };
      } catch (error) {
        finalQueue = { error: error.code ?? error.name, cleared_at: clearedAt, probe_errors: probeErrors };
      }
    }
  } finally {
    agent.destroy();
  }
  const completed = requests.filter(record => record.ok).length;
  const recovered = finalQueue?.cleared_at != null && finalQueue.cleared_at <= deadline
    && finalQueue.tasks === 0 && finalQueue.conversions === 0 && finalQueue.failures === 0;
  const exportsMet = !auditSample || (exports.length === Math.ceil(steadySeconds / 60) && exports.every(row => row.ok));
  const result = { workload: auditSample ? 'A2.4' : 'A2.3', ...(auditSample && { exports, exportsMet }), pdf_fixture: 'text-paragraphs-v2', tenant, folder, start, end,
    drain_seconds: drainSeconds, blocked,
    planned: requests.length, completed, recovered, all_met: completed === requests.length && recovered && exportsMet,
    final_queue: finalQueue, requests };
  writeFileSync(report, JSON.stringify(result, null, 2) + '\n', { flag: 'wx', mode: 0o600 });
  return { tenant, planned: result.planned, completed, recovered, all_met: result.all_met, report };
}

module.exports = { fixtureBytes, interference };
