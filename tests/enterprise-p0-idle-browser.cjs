// Measure A2.1 in the real workbench. Read one disposable instance's
// connection settings and accounts on stdin. Never include credentials in reports.
const assert = require('node:assert/strict');
const { createHash, X509Certificate } = require('node:crypto');
const fs = require('node:fs');
const { setTimeout: delay } = require('node:timers/promises');
const { chromium } = require('playwright-core');
const { mixed } = require('./enterprise-p0-mixed.cjs');
const { interference } = require('./enterprise-p0-interference.cjs');

function instrumentPage() {
  const stats = { session: [], streams: [], errors: [], visibility: [] };
  window.sagIdleStats = stats;
  const now = () => Math.round(performance.timeOrigin + performance.now());
  const recordVisibility = () => stats.visibility.push([now(), document.visibilityState]);
  recordVisibility();
  document.addEventListener('visibilitychange', recordVisibility);
  const fetch = window.fetch.bind(window);
  window.fetch = async (input, options) => {
    const url = new URL(input instanceof Request ? input.url : String(input), location.href);
    const session = url.origin === location.origin && url.pathname === '/enterprise/session';
    const events = url.origin === location.origin && url.pathname === '/enterprise/events';
    if (!session && !events) return fetch(input, options);
    const start = now();
    const poll = session ? { start, end: null } : null;
    if (poll) stats.session.push(poll);
    try {
      const response = await fetch(input, options);
      if (poll) {
        poll.status = response.status;
        void response.clone().json().then(
          () => { poll.end = now(); },
          error => { poll.end = now(); poll.error = error.name; },
        );
      }
      if (events && response.ok) {
        const stream = { start, opened: now(), frames: [], end: null };
        stats.streams.push(stream);
        // Observe the browser's existing stream. Do not open another connection.
        void (async () => {
          const reader = response.clone().body.getReader();
          const decoder = new TextDecoder();
          let pending = '';
          try {
            while (true) {
              const { done, value } = await reader.read();
              if (done) break;
              pending += decoder.decode(value, { stream: true });
              let frameEnd;
              while ((frameEnd = pending.indexOf('\n\n')) !== -1) {
                const kind = pending.startsWith(': heartbeat') ? 'heartbeat'
                  : pending.startsWith(': connected') ? 'connected' : 'event';
                stream.frames.push({ at: now(), kind });
                pending = pending.slice(frameEnd + 2);
              }
            }
          } catch {
            stream.interrupted = true;
          } finally {
            stream.end = now();
            reader.releaseLock();
          }
        })();
      }
      if (events && !response.ok) stats.errors.push({ at: now(), endpoint: 'events', status: response.status });
      return response;
    } catch (error) {
      if (poll) {
        poll.end = now();
        poll.error = error.name;
      } else {
        stats.errors.push({ at: now(), endpoint: 'events', name: error.name });
      }
      throw error;
    }
  };
}

function percentile(values, percent) {
  if (!values.length) return null;
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.ceil(sorted.length * percent) - 1];
}

function latency(values) {
  return {
    samples: values.length,
    p50_ms: percentile(values, 0.5),
    p95_ms: percentile(values, 0.95),
    p99_ms: percentile(values, 0.99),
    max_ms: values.length ? Math.max(...values) : null,
  };
}

function streamCovers(stream, start, end) {
  return stream.opened <= start && (stream.end === null || stream.end >= end);
}

async function captureStats(pages) {
  await Promise.all(pages.map(async ({ page, row }) => {
    try {
      row.stats = await page.evaluate(() => window.sagIdleStats);
    } catch (error) {
      row.captureFailure = error.name;
    }
  }));
}

function summarize(rows, start, end) {
  const within = at => at >= start && at < end;
  const groups = {};
  for (const tenant of [...new Set(rows.map(row => row.tenant))]) {
    const selected = rows.filter(row => row.tenant === tenant);
    const connected = selected.filter(row => row.stats?.streams.some(stream => stream.opened < end));
    const sustained = connected.filter(row =>
      row.stats.streams.some(stream => streamCovers(stream, start, end)));
    const polls = selected.flatMap(row => row.stats?.session ?? []).filter(row => within(row.start));
    const errors = selected.flatMap(row => row.stats?.errors ?? []).filter(row => within(row.at));
    const validPolls = polls.filter(row => row.status === 200 && row.end !== null && !row.error
      && row.end - row.start <= 1000);
    const heartbeatGaps = sustained.flatMap(row => {
      const stream = row.stats.streams.find(item => streamCovers(item, start, end));
      const beats = [start, ...stream.frames.filter(frame => within(frame.at) && frame.kind === 'heartbeat')
        .map(frame => frame.at), end];
      return beats.slice(1).map((stamp, index) => stamp - beats[index]);
    });
    const background = selected.filter(row => {
      const changes = row.stats?.visibility ?? [];
      return changes.filter(([at]) => at <= start).at(-1)?.[1] !== 'visible'
        || changes.some(([at, state]) => within(at) && state !== 'visible');
    }).length;
    const loginMs = selected.filter(row => row.readyAt).map(row => row.readyAt - row.scheduledAt);
    const loginTime = latency(loginMs);
    const pollTime = latency(validPolls.map(row => row.end - row.start));
    const failures = polls.length - validPolls.length;
    const attempts = polls.length;
    const pollGaps = selected.flatMap(row => {
      const starts = row.stats?.session.filter(poll => within(poll.start)).map(poll => poll.start) ?? [];
      const boundaries = [start, ...starts, end];
      return boundaries.slice(1).map((at, index) => at - boundaries[index]);
    });
    const complete = sustained.filter(row => row.readyAt).length;
    groups[tenant] = {
      planned: selected.length,
      directory_ready: loginMs.length,
      connected: connected.length,
      sustained: sustained.length,
      directory_and_sustained_sse: complete,
      background_or_unavailable: background,
      login: loginTime,
      poll: pollTime,
      observed_polls: attempts,
      observed_poll_failures: failures,
      max_observed_poll_gap_ms: Math.max(...pollGaps),
      sse_errors: errors.filter(row => row.endpoint === 'events').length,
      max_heartbeat_gap_ms: heartbeatGaps.length ? Math.max(...heartbeatGaps) : null,
      diagnostic_checks_passed: complete === selected.length && !selected.some(row => row.captureFailure)
        && background === 0
        && (loginMs.length < 100 ? loginTime.max_ms : loginTime.p95_ms) <= 3000
        && attempts > 0 && failures / attempts < 0.001
        && (validPolls.length < 100 ? pollTime.max_ms : pollTime.p95_ms) <= 500
        && !errors.some(row => row.endpoint === 'events')
        && heartbeatGaps.length > 0 && Math.max(...heartbeatGaps) <= 25000,
    };
  }
  return groups;
}

async function run(input) {
  const { origin, accounts, certificate, browserPath, report, warmupSeconds = 120, steadySeconds = 600,
    loginIntervalMs = 1000, offlineSeconds = 0, offlineMarker, recoverySeconds = 30, checkIsolation = false } = input;
  assert(accounts.length >= 1 && accounts.length <= 100);
  assert(new Set(accounts.map(item => item.login)).size === accounts.length);
  assert(Number.isFinite(warmupSeconds) && warmupSeconds >= 0);
  assert(Number.isFinite(steadySeconds) && steadySeconds >= 25);
  assert(Number.isFinite(loginIntervalMs) && loginIntervalMs >= 0);
  assert(Number.isFinite(offlineSeconds) && offlineSeconds >= 0);
  assert(offlineSeconds === 0 || offlineMarker, 'Use the TCP relay to interrupt established connections');
  assert(Number.isFinite(recoverySeconds) && recoverySeconds > 0);
  const args = ['--no-proxy-server', '--disable-backgrounding-occluded-windows',
    '--disable-background-timer-throttling', '--disable-renderer-backgrounding'];
  if (new URL(origin).protocol === 'https:') {
    const pin = createHash('sha256').update(new X509Certificate(fs.readFileSync(certificate))
      .publicKey.export({ type: 'spki', format: 'der' })).digest('base64');
    args.push('--ignore-certificate-errors-spki-list=' + pin);
  }
  const browser = await chromium.launch({ executablePath: browserPath, headless: !input.headed, args });
  const rows = [];
  const instrumentation = { browser: browser.version(), warmupSeconds, steadySeconds };
  try {
    const pages = [];
    // Load the login forms before the scheduled arrivals.
    for (const account of accounts) {
      const row = { user: account.login, tenant: account.tenantLabel, entryRequests: [] };
      rows.push(row);
      try {
        const context = await browser.newContext({ locale: 'zh-CN' });
        const page = await context.newPage();
        page.setDefaultTimeout(8000);
        const target = request => {
          const url = new URL(request.url());
          return url.origin === origin && /^\/enterprise\/(login|switch|workspace|folders|events)$/.test(url.pathname)
            ? url.pathname : null;
        };
        page.on('response', response => {
          const endpoint = target(response.request());
          if (endpoint) row.entryRequests.push({ at: Date.now(), endpoint, status: response.status() });
        });
        page.on('requestfailed', request => {
          const endpoint = target(request);
          if (endpoint) row.entryRequests.push({ at: Date.now(), endpoint, error: request.failure()?.errorText });
        });
        await page.addInitScript(instrumentPage);
        await page.goto(origin, { waitUntil: 'domcontentloaded', timeout: 10000 });
        await page.locator('#enterprise-user').fill(account.login);
        await page.locator('#enterprise-password').fill(account.password);
        pages.push({ context, page, account, row });
      } catch (error) {
        row.failure = { stage: 'load login form', name: error.name };
      }
    }
    const begin = Date.now() + 200;
    await Promise.all(pages.map(async ({ page, account, row }) => {
      row.scheduledAt = begin + accounts.indexOf(account) * loginIntervalMs;
      await delay(Math.max(0, row.scheduledAt - Date.now()));
      row.dispatchedAt = Date.now();
      let stage = 'submit login';
      try {
        await page.getByRole('button', { name: '登录', exact: true }).click();
        stage = 'select tenant';
        await page.locator('#enterprise-tenant').selectOption(account.tenantId);
        stage = 'open folder';
        const library = page.getByRole('region', { name: /^(文件列表|网格视图)$/ });
        const heading = library.getByRole('heading', { name: account.folder, exact: true });
        const folderButton = page.locator('#workspace-sidebar').getByRole('button', { name: account.folder, exact: true });
        await heading.or(folderButton).first().waitFor();
        if (!await heading.isVisible()) await folderButton.click();
        await heading.waitFor();
        row.readyAt = Date.now();
      } catch (error) {
        row.failure = { stage, name: error.name };
      }
    }));
    await delay(warmupSeconds * 1000);
    const common = input.commonLoad;
    const activeAtEntry = await Promise.all(pages.map(({ page, row }) =>
      page.evaluate(() => window.sagIdleStats.streams.some(stream => stream.end === null
        && stream.frames.some(frame => frame.kind === 'connected')))
        .then(connected => connected && Boolean(row.readyAt)).catch(() => false)));
    const start = Date.now() + 50;
    let end = start + steadySeconds * 1000;
    const blocked = common && (pages.length !== accounts.length || !activeAtEntry.every(Boolean));
    const measureBrowser = async (from, to) => {
      await captureStats(pages);
      const unfinished = rows.flatMap(row => row.stats?.session ?? [])
        .filter(poll => poll.start >= from && poll.start < to && poll.end === null);
      const wait = Math.max(0, ...unfinished.map(poll => poll.start + 1000 - Date.now()));
      if (wait > 0) {
        await delay(wait);
        await captureStats(pages);
      }
      return summarize(rows, from, to);
    };
    const workload = common ? mixed({ ...common, origin, start, steadySeconds, blocked, measureBrowser }) : Promise.resolve(null);
    const ingest = common?.ingest ? interference({ ...common.ingest, ca: common.ca,
      origin, start, steadySeconds, drainSeconds: common.drainSeconds, blocked }) : Promise.resolve(null);
    const [mixedResult, ingestResult] = await Promise.all([workload, ingest,
      common?.loadReduction ? null : delay(Math.max(0, end + (common?.drainSeconds ?? 0) * 1000 - Date.now()))]);
    if (common?.loadReduction) {
      end = mixedResult.end;
      if (!blocked) await delay(Math.max(0, end + common.drainSeconds * 1000 - Date.now()));
    }
    const beforeFault = await Promise.all(pages.map(async ({ page, row }) => {
      try {
        return await page.evaluate(at => window.sagIdleStats.streams.some(stream =>
          stream.opened <= at && (stream.end === null || stream.end >= at)), end);
      } catch (error) {
        row.captureFailure = error.name;
        return false;
      }
    }));
    const online = pages.filter((_, index) => beforeFault[index]);
    const recoveryResults = [];
    if (offlineSeconds > 0 && online.length) {
      const offlineAt = Date.now();
      fs.writeFileSync(offlineMarker, '', { flag: 'wx', mode: 0o600 });
      try {
        await delay(offlineSeconds * 1000);
      } finally {
        fs.unlinkSync(offlineMarker);
      }
      const onlineAt = Date.now();
      await Promise.all(online.map(async ({ page, row, account }) => {
        const recovery = { user: row.user, offlineAt, onlineAt };
        recoveryResults.push(recovery);
        try {
          const reconnected = await page.waitForFunction(since =>
            window.sagIdleStats.streams.find(stream =>
              stream.opened >= since && stream.frames.some(frame => frame.kind === 'connected'))?.opened,
          onlineAt, { timeout: recoverySeconds * 1000 });
          recovery.sse_ms = await reconnected.jsonValue() - onlineAt;
          await page.waitForFunction(since =>
            window.sagIdleStats.session.some(poll => poll.start >= since && poll.status === 200
              && poll.end !== null && !poll.error),
          onlineAt, { timeout: Math.max(1, recoverySeconds * 1000 - (Date.now() - onlineAt)) });
          await page.getByRole('region', { name: '文件列表' }).getByRole('heading',
            { name: account.folder, exact: true }).waitFor({ timeout: Math.max(1,
            recoverySeconds * 1000 - (Date.now() - onlineAt)) });
          recovery.ready_ms = Date.now() - onlineAt;
        } catch (error) {
          recovery.failure = error.name;
        }
      }));
    }
    await captureStats(pages);
    if (checkIsolation) {
      const represented = new Set();
      for (const { page, account, row } of online.filter(item => item.row.readyAt)) {
        if (represented.has(row.tenant)) continue;
        represented.add(row.tenant);
        row.isolation = await page.evaluate(async ({ tenantId, ownTerm, otherTerm, ownId, otherId, ownSha }) => {
          const state = await (await fetch('/enterprise/session')).json();
          if (state.tenant_id !== tenantId) throw Error('selected tenant changed');
          const headers = { 'X-Sag-Tenant': state.tenant_id, 'X-Sag-Scope': String(state.scope_version) };
          const search = async query => {
            const response = await fetch('/enterprise/search', {
              method: 'POST', headers: { ...headers, 'Content-Type': 'application/json' },
              body: JSON.stringify({ query, mode: 'quick' }),
            });
            if (!response.ok) throw Error('search HTTP ' + response.status);
            return (await response.json()).hits.map(hit => ({
              id: hit.file_id ?? hit.resource_id, containsTerm: hit.candidate?.content?.includes(query) ?? false,
            }));
          };
          const own = await search(ownTerm);
          const foreign = await search(otherTerm);
          const download = id => fetch('/enterprise/file/download?file_id=' + encodeURIComponent(id), { headers });
          const original = await download(ownId);
          const bytes = original.ok ? await original.arrayBuffer() : null;
          const digest = bytes && Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256', bytes)),
            byte => byte.toString(16).padStart(2, '0')).join('');
          const denied = await download(otherId);
          const ownHit = own.some(hit => hit.id === ownId && hit.containsTerm);
          const foreignHit = foreign.some(hit => hit.id === otherId || hit.containsTerm);
          return { ownSha, digest, own: ownHit, foreign: foreignHit,
            download_status: original.status, denied_status: denied.status,
            passed: ownHit && !foreignHit && ownSha === digest && denied.status === 404 };
        }, account.isolation).catch(error => ({ passed: false, error: error.name }));
      }
    }
    const groups = summarize(rows, start, end);
    const result = { ...instrumentation, measurement: 'local diagnostic', polling: 'observed fetches only',
      start, end, groups, mixed: mixedResult, ...(ingestResult && { interference: ingestResult }),
      recovery: recoveryResults, pages: rows };
    fs.writeFileSync(report, JSON.stringify(result, null, 2) + '\n', { mode: 0o600, flag: 'wx' });
    console.log(JSON.stringify({ browser: result.browser, groups, mixed: mixedResult,
      ...(ingestResult && { interference: ingestResult }),
      recovered: recoveryResults.filter(r => !r.failure).length,
      recovery_attempts: recoveryResults.length }));
    if (!common?.loadReduction && Object.values(groups).some(group => !group.diagnostic_checks_passed)
        || mixedResult && !mixedResult.all_met
        || ingestResult && !ingestResult.all_met
        || recoveryResults.some(row => row.failure) || rows.some(row => row.captureFailure || row.isolation?.passed === false)) {
      process.exitCode = 1;
    }
  } finally {
    await browser.close();
  }
}

run(JSON.parse(fs.readFileSync(0, 'utf8'))).catch(error => {
  console.error('Enterprise idle browser measurement failed:', error.message);
  process.exitCode = 1;
});
