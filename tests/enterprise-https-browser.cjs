// Exercise the original workbench through direct TLS in a real Chromium.
// The test pins this disposable server's certificate; CA verification is
// separately exercised by enterprise-launcher-e2e.py.
const assert = require('node:assert/strict');
const { createHash, X509Certificate } = require('node:crypto');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { once } = require('node:events');

const pause = ms => new Promise(resolve => setTimeout(resolve, ms));
async function wait(fn, timeout = 30000) {
  const until = Date.now() + timeout;
  let last;
  while (Date.now() < until) {
    try { last = await fn(); if (last) return last; } catch (error) { last = error.message; }
    await pause(150);
  }
  throw Error('browser timeout: ' + String(last));
}

async function main() {
  let input = '';
  for await (const chunk of process.stdin) input += chunk;
  const { origin, password, tenant, cert } = JSON.parse(input);
  const pin = createHash('sha256').update(new X509Certificate(fs.readFileSync(cert))
    .publicKey.export({ type:'spki', format:'der' })).digest('base64');
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'sag-https-browser-'));
  const binary = process.env.CHROMIUM_PATH || 'chromium';
  const browser = spawn(binary, ['--headless', '--no-sandbox', '--no-proxy-server',
    '--disable-gpu', '--remote-debugging-port=0', '--user-data-dir='+profile,
    '--ignore-certificate-errors-spki-list='+pin, 'about:blank'],
    { stdio:'ignore', detached:true });
  let socket;
  try {
    const port = await wait(() => fs.readFileSync(path.join(profile,'DevToolsActivePort'),'utf8').split('\n')[0]);
    const target = await (await fetch(`http://127.0.0.1:${port}/json/new?about:blank`, {method:'PUT'})).json();
    socket = new WebSocket(target.webSocketDebuggerUrl);
    await once(socket, 'open');
    let counter = 0;
    const pending = new Map();
    socket.addEventListener('message', event => {
      const message = JSON.parse(event.data), promise = pending.get(message.id);
      if (!promise) return;
      pending.delete(message.id);
      if (message.error) promise.reject(Error(message.error.message)); else promise.resolve(message.result);
    });
    function cdp(method, params={}) {
      const id = ++counter;
      return new Promise((resolve,reject) => {
        pending.set(id,{resolve,reject}); socket.send(JSON.stringify({id,method,params}));
      });
    }
    async function evaluate(expression) {
      const result = await cdp('Runtime.evaluate',{expression,returnByValue:true,awaitPromise:true});
      if (result.exceptionDetails) throw Error(result.exceptionDetails.text);
      return result.result.value;
    }
    await cdp('Page.enable');
    await cdp('Emulation.setDeviceMetricsOverride',{width:1280,height:900,deviceScaleFactor:1,mobile:false});
    await cdp('Page.addScriptToEvaluateOnNewDocument',{source:
      "Object.defineProperty(navigator,'language',{get:()=> 'zh-CN'});Object.defineProperty(navigator,'languages',{get:()=> ['zh-CN','zh']})"});
    await cdp('Page.navigate',{url:origin});
    await wait(() => evaluate("!!document.querySelector('#enterprise-user')"));
    await evaluate(`(() => {
      const set = (selector,value) => { const el=document.querySelector(selector);
        el.value=value;el.dispatchEvent(new Event('input',{bubbles:true})); };
      set('#enterprise-user','owner');set('#enterprise-password',${JSON.stringify(password)});
      document.querySelector('form').requestSubmit();return true;
    })()`);
    await wait(() => evaluate("!!document.querySelector('#enterprise-tenant')"));
    const hasAdmin = await evaluate("[...document.querySelectorAll('button')].some(x=>x.innerText.trim()==='系统管理')");
    assert(hasAdmin, 'system admin entry missing');
    await evaluate("[...document.querySelectorAll('button')].find(x=>x.innerText.trim()==='系统管理').click()");
    await wait(() => evaluate("document.querySelector('main.management')?.innerText.includes('租户管理')"));
    assert(await evaluate("document.querySelector('main.management').innerText.includes('用户管理')"));
    await evaluate("document.querySelector('[aria-label=返回上一层]').click()");
    await evaluate(`(() => {let e=document.querySelector('#enterprise-tenant');e.value=${JSON.stringify(tenant)};
      e.dispatchEvent(new Event('change',{bubbles:true}));return true})()`);
    await wait(() => evaluate("!!document.querySelector('button[aria-label=设置]')"));
    await evaluate("document.querySelector('button[aria-label=企业管理]').click()");
    await wait(() => evaluate("!!document.querySelector('main.management')"));
    const management = await evaluate("document.querySelector('main.management').innerText");
    for (const name of ['用户管理','租户管理','成员管理','目录授权','组织']) assert(management.includes(name), name);
    await evaluate("document.querySelector('main.management [aria-label=返回上一层]').click()");
    await evaluate("document.querySelector('button[aria-label=设置]').click()");
    await wait(() => evaluate("document.querySelector('[role=dialog]')?.innerText.includes('模型设置')"));
    const content = await evaluate("document.querySelector('[role=dialog]').innerText");
    for (const name of ['文件设置','模型设置','问答设置','搜索设置','数据源','CLI设置',
      '远程服务']) {
      assert(content.includes(name), 'missing original or enterprise settings entry: ' + name);
    }
    console.log('PASS: Chromium HTTPS login, system administration and original workspace settings.');
  } finally {
    if (socket) socket.close();
    if (browser.exitCode === null) {
      process.kill(-browser.pid,'SIGTERM');
      await Promise.race([once(browser,'close'),pause(5000)]);
    }
    fs.rmSync(profile,{recursive:true,force:true});
  }
}
main().catch(error => { console.error(error.stack); process.exitCode=1; });
