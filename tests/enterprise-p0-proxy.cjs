// Loopback HTTPS termination for the P0 benchmark. Preserve the external
// Host and Origin and stream responses to Chromium without buffering SSE.
const { Agent, request } = require('node:http');
const { createServer } = require('node:https');
const { appendFileSync, readFileSync, writeFileSync } = require('node:fs');

const { pool, traceSocket, monitorLoop } = require('./enterprise-p0-transport.cjs');

function forwardHeaders(headers) {
  const result = { ...headers };
  for (const name of [
    ...String(headers.connection ?? '').split(',').map(token => token.trim().toLowerCase()).filter(Boolean),
    'connection', 'keep-alive', 'proxy-authenticate', 'proxy-authorization',
    'te', 'trailer', 'transfer-encoding', 'upgrade',
  ]) delete result[name];
  return result;
}

const { backend, host = '127.0.0.1', certificate, key, ready, trace, maxSockets = 96 } = JSON.parse(readFileSync(0, 'utf8'));
if (!Number.isInteger(backend) || backend < 1 || backend > 65535) throw Error('Invalid loopback backend port');
if (trace) monitorLoop(gap => appendFileSync(trace + '.gaps', JSON.stringify(gap) + '\n', { mode: 0o600 }));
const connections = new Set();
const agent = pool(Agent, { maxSockets, maxFreeSockets: 16 });
const proxy = createServer({ cert: readFileSync(certificate), key: readFileSync(key) }, (incoming, outgoing) => {
  const id = trace ? incoming.headers['x-sag-benchmark-id'] : null;
  const record = typeof id === 'string' && /^[0-9a-f-]{36}$/.test(id) ? {
    id, arrived_at: Date.now(), frontend_port: incoming.socket.remotePort,
  } : null;
  // Keep entry evidence even if the response never reaches its close handler.
  const emit = phase => {
    if (record) appendFileSync(trace, JSON.stringify({ ...record, phase, at: Date.now() }) + '\n', { mode: 0o600 });
  };
  emit('entry');
  const headers = forwardHeaders(incoming.headers);
  delete headers['x-sag-benchmark-id'];
  const upstream = request({ hostname: '127.0.0.1', port: backend, path: incoming.url, method: incoming.method,
    headers, agent }, response => {
    if (record) {
      record.upstream_status = response.statusCode;
      record.upstream_request_id = response.headers['x-request-id'];
      emit('response');
    }
    outgoing.writeHead(response.statusCode, forwardHeaders(response.headers));
    response.on('error', error => {
      if (record) record.upstream_response_error = error.code;
      outgoing.destroy(error);
    });
    response.pipe(outgoing);
  });
  if (record) traceSocket(upstream, record, 'upstream', emit);
  upstream.on('error', error => {
    if (record) { record.upstream_request_error = error.code; emit('error'); }
    if (outgoing.headersSent) outgoing.destroy();
    else {
      outgoing.writeHead(502, { 'Content-Type': 'text/plain' });
      outgoing.end('Loopback HTTP backend unavailable');
    }
  });
  if (record) outgoing.once('finish', () => { record.frontend_finished_at = Date.now(); });
  outgoing.on('close', () => {
    if (record) {
      record.closed_at = Date.now();
      record.response_finished = outgoing.writableFinished;
      emit('close');
    }
    if (!outgoing.writableFinished) upstream.destroy();
  });
  incoming.pipe(upstream);
});
proxy.on('connection', socket => {
  connections.add(socket);
  socket.on('close', () => connections.delete(socket));
});
proxy.listen(0, host, () => {
  writeFileSync(ready, JSON.stringify({ port: proxy.address().port }), { flag: 'wx', mode: 0o600 });
});
process.once('SIGTERM', () => {
  proxy.close();
  for (const socket of connections) socket.destroy();
  agent.destroy();
});
