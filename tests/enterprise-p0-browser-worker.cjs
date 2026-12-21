// SSH worker for a disposable load run. Credentials arrive on stdin and stay in memory.
const fs = require('node:fs');
const net = require('node:net');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
const { performance } = require('node:perf_hooks');

async function run() {
  const { input, certificatePem } = JSON.parse(fs.readFileSync(0, 'utf8'));
  const origin = new URL(input.origin);
  const rtt = [];
  for (let i = 0; i < 8; i++) {
    const start = performance.now();
    await new Promise((resolve, reject) => {
      const socket = net.connect(Number(origin.port || 443), origin.hostname);
      socket.setTimeout(2000, () => socket.destroy(new Error('load target did not accept TCP')));
      socket.once('error', reject);
      socket.once('connect', () => {
        rtt.push(performance.now() - start);
        socket.destroy();
        resolve();
      });
    });
  }
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'sag-f11-browser-'));
  try {
    input.certificate = path.join(dir, 'certificate.pem');
    input.report = path.join(dir, 'browser.json');
    fs.writeFileSync(input.certificate, certificatePem);
    if (input.commonLoad) {
      input.commonLoad.ca = input.certificate;
      input.commonLoad.mixedReport = path.join(dir, 'mixed.json');
      if (input.commonLoad.ingest) input.commonLoad.ingest.report = path.join(dir, 'interference.json');
    }
    const cmd = spawnSync(process.execPath, [path.join(__dirname, 'enterprise-p0-idle-browser.cjs')], {
      input: JSON.stringify(input), encoding: 'utf8', maxBuffer: 16 * 1024 * 1024,
    });
    if (cmd.error) throw cmd.error;
    const reports = {};
    for (const name of ['browser', 'mixed', 'interference']) {
      const file = path.join(dir, name + '.json');
      if (fs.existsSync(file)) reports[name] = JSON.parse(fs.readFileSync(file, 'utf8'));
    }
    process.stdout.write(JSON.stringify({ status: cmd.status ?? 1, output: cmd.stdout,
      has_driver_errors: Boolean(cmd.stderr?.trim()), reports,
      worker: { host: os.hostname(), platform: os.platform(), node: process.version,
        logical_cpus: os.cpus().length, memory_bytes: os.totalmem(), tcp_connect_ms: rtt } }));
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

run().catch(error => { console.error(error.message); process.exitCode = 1; });
