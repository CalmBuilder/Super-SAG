// A benchmark connection may sit idle between 10 s question bursts. Retire
// idle sockets before either the HTTPS proxy or the HTTP/1 service closes them.
// Active requests keep their own deadlines, including streaming responses.
const IDLE_MS = 3000;
const sockets = new WeakMap();

function pool(Agent, options) {
  class BenchmarkAgent extends Agent {
    keepSocketAlive(socket) {
      if (!super.keepSocketAlive(socket)) return false;
      const state = sockets.get(socket);
      if (state) state.freeAt = Date.now();
      socket.setTimeout(Math.min(socket.timeout || IDLE_MS, IDLE_MS));
      return true;
    }
    reuseSocket(socket, request) {
      super.reuseSocket(socket, request);
      const state = sockets.get(socket);
      if (state) state.current = undefined;
      socket.setTimeout(0);
    }
  }
  return new BenchmarkAgent({ ...options, keepAlive: true });
}

function traceSocket(request, trace, side, emit = () => {}) {
  request.once('socket', socket => {
    let state = sockets.get(socket);
    if (!state) {
      state = {};
      sockets.set(socket, state);
      if (socket.connecting) {
        socket.once('connect', () => { trace[side + '_tcp_connected_at'] = Date.now(); });
        if (socket.encrypted) {
          socket.once('secureConnect', () => { trace[side + '_tls_ready_at'] = Date.now(); });
        }
      }
      // One listener per physical connection, even across many reuses.
      for (const event of ['timeout', 'end', 'close']) {
        socket.on(event, () => {
          const current = state.current;
          if (current) {
            current.trace[side + '_socket_' + event + '_at'] = Date.now();
            current.emit('socket_' + event);
          }
        });
      }
    }
    state.current = { trace, emit };
    const now = Date.now();
    trace[side + '_socket_assigned_at'] = now;
    trace[side + '_reused_socket'] = request.reusedSocket;
    if (request.reusedSocket && state.freeAt !== undefined) {
      trace[side + '_last_free_at'] = state.freeAt;
      trace[side + '_idle_ms'] = now - state.freeAt;
    }
    state.freeAt = undefined;
    const port = () => { trace[side + '_local_port'] = socket.localPort; };
    if (socket.connecting) socket.once('connect', port);
    else port();
    emit('assigned');
  });
  request.once('finish', () => {
    trace[side + '_request_finished_at'] = Date.now();
    emit('sent');
  });
}

// Record scheduling gaps without relying on synchronized clocks between machines.
function monitorLoop(report, interval = 50, threshold = 100) {
  let previous = performance.now();
  let wall = Date.now();
  const timer = setInterval(() => {
    const now = performance.now();
    const at = Date.now();
    const elapsed = Math.round(now - previous);
    if (elapsed >= interval + threshold || Math.abs(at - wall - elapsed) >= threshold) {
      report({ from: wall, at, elapsed_ms: elapsed, interval_ms: interval });
    }
    wall = at;
    previous = now;
  }, interval);
  timer.unref();
  return () => clearInterval(timer);
}

module.exports = { pool, traceSocket, IDLE_MS, monitorLoop };
