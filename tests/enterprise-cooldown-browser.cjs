// Only run against the disposable loopback deployment created by enterprise-cooldown-e2e.py.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const {spawnSync} = require('node:child_process');
const {createHash, X509Certificate} = require('node:crypto');
const {chromium} = require('playwright-core');

async function main() {
  let raw = '';
  for await (const chunk of process.stdin) raw += chunk;
  const {origin, password, cert, launcher, data, tenant, clock} = JSON.parse(raw);
  assert.equal(new URL(origin).hostname, '127.0.0.1');
  const pin = createHash('sha256').update(new X509Certificate(fs.readFileSync(cert))
    .publicKey.export({type:'spki', format:'der'})).digest('base64');
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
    args:['--no-sandbox','--no-proxy-server','--ignore-certificate-errors-spki-list='+pin]});
  try {
    const page = await browser.newPage({locale:'zh-CN'});
    page.setDefaultTimeout(10000);
    let submissions = 0;
    page.on('request', r=>{ if (r.url()===origin+'/enterprise/login') submissions++; });
    await page.goto(origin);
    async function web(login, secret, status, seconds) {
      await page.locator('#enterprise-user').fill(login);
      await page.locator('#enterprise-password').fill(secret);
      const pending = page.waitForResponse(r=>r.url()===origin+'/enterprise/login');
      await page.getByRole('button',{name:'登录',exact:true}).click();
      const response = await pending;
      assert.equal(response.status(), status);
      if (status===200) return page.locator('#enterprise-tenant').waitFor();
      const body = await response.json();
      assert.equal(body.error.code, status===429?'account_cooldown':'sign_in_required');
      assert.equal(await response.headerValue('retry-after'), seconds ? String(seconds) : null);
      await page.getByRole('alert').filter({hasText:body.error.message}).waitFor();
      if (seconds) assert(body.error.message.includes(' '+seconds+' 秒'));
    }
    function cli(secret, status) {
      const result = spawnSync(launcher, ['enterprise','--data-dir',data,'session','login',
        '--server',origin,'--login',' OWNER ','--tenant-id',tenant,'--password-stdin'],
        {input:secret+'\n', encoding:'utf8', timeout:15000});
      assert(result.status>0 && result.stderr.includes(String(status)));
      assert(!result.stderr.includes(secret));
      if (status===429) assert(result.stderr.includes('account_cooldown') && result.stderr.includes('秒后重试'));
    }
    for (let i=0; i<5; i++) {
      if (i%2) cli('bad-password',401);
      else await web('Owner','bad-password',401);
    }
    const start = performance.now();
    cli(password,429);
    if (clock) fs.writeFileSync(clock,'29000');
    else await new Promise(resolve=>setTimeout(resolve,Math.max(0,start+29000-performance.now())));
    await web('owner',password,429,1);
    if (clock) fs.writeFileSync(clock,'30000');
    else await new Promise(resolve=>setTimeout(resolve,Math.max(0,start+30050-performance.now())));
    await web('owner',password,200);
    assert.equal(submissions,5);
    console.log('PASS Chromium + CLI 5 x 401, cooldown, 29s remaining 1, 30s success, no replay');
  } finally { await browser.close(); }
}
main().catch(err=>{console.error(err.name, err.stack.split('\n').filter(x=>x.trim().startsWith('at ')).slice(0,4)); process.exitCode=1;});
