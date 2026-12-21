// Set CERTUTIL to the Linux NSS certutil executable to exercise HSTS with isolated trust.
// Otherwise pin the temporary leaf key and only check the header.
const assert = require('node:assert/strict');
const { chromium } = require('playwright-core');
const { spawn, execFileSync } = require('node:child_process');
const { randomUUID, createHash, X509Certificate } = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const { once } = require('node:events');
const { createServer } = require('node:net');
const { setTimeout: pause } = require('node:timers/promises');

function configureTrust(root, cert, key, env) {
  if (process.platform !== 'linux') throw Error('Isolated NSS test requires Linux');
  const openssl = (...args) => execFileSync('openssl', args, {cwd:root, stdio:'ignore'});
  openssl('req','-new','-x509','-newkey','rsa:2048','-nodes','-days','1',
    '-subj','/CN=Isolated test CA','-addext','basicConstraints=critical,CA:TRUE',
    '-keyout','ca.key','-out','ca.crt');
  openssl('req','-new','-newkey','rsa:2048','-nodes','-subj','/CN=sag.test',
    '-keyout',key,'-out','server.csr');
  fs.writeFileSync(path.join(root,'extensions'),
    'subjectAltName=DNS:sag.test\nbasicConstraints=CA:FALSE\nextendedKeyUsage=serverAuth\n');
  openssl('x509','-req','-in','server.csr','-CA','ca.crt','-CAkey','ca.key',
    '-CAcreateserial','-days','1','-extfile','extensions','-out',cert);
  // Chromium has used both locations. Neither may point at the operator's profile.
  const isolated = {...env, HOME:root, XDG_DATA_HOME:path.join(root,'.local/share')};
  for (const dir of ['.pki/nssdb','.local/share/pki/nssdb']) {
    const db = path.join(root,dir);
    fs.mkdirSync(db,{recursive:true});
    const nss = (...args) => execFileSync(process.env.CERTUTIL,['-d','sql:'+db,...args],
      {cwd:root,env:isolated});
    nss('-N','--empty-password');
    nss('-A','-n','test-ca','-t','C,,','-i','ca.crt');
  }
  return isolated;
}

async function checkUpgrade(page, origin) {
  const cdp = await page.context().newCDPSession(page);
  await cdp.send('Network.enable');
  const http = origin.replace('https:', 'http:')+'/';
  const redirects = [];
  cdp.on('Network.requestWillBeSent', ({redirectResponse}) => {
    if (redirectResponse?.url === http) redirects.push(redirectResponse);
  });
  const response = await page.goto(http);
  assert.equal(response.url(),origin+'/');
  assert(redirects.some(r => r.status === 307 && r.headers['Non-Authoritative-Reason'] === 'HSTS'));
  await cdp.detach();
  console.log('PASS trusted domain HTTP upgrade, internal 307 HSTS');
}

async function run(root) {
  const binary = path.resolve(process.argv[2]);
  const env = {...process.env, XDG_CONFIG_HOME: root, APPDATA: root};
  const cli = ['enterprise', '--data-dir', path.join(root, 'data')];
  const password = randomUUID();
  const tenant = execFileSync(binary, [...cli, 'init', '--login', 'owner', '--tenant', '验收',
    '--password-stdin'], {input: password+'\n', env, encoding:'utf8'}).trim().split(' ').at(-1);
  const socket = createServer();
  socket.listen(0, '127.0.0.1');
  await once(socket, 'listening');
  const port = socket.address().port;
  await new Promise(resolve => socket.close(resolve));
  const origin = 'https://sag.test:'+port;
  const cert = path.join(root,'test.pem'), key = path.join(root,'test.key');
  const args = ['--no-proxy-server','--host-resolver-rules=MAP sag.test 127.0.0.1'];
  let browserEnv = env;
  if (process.env.CERTUTIL) {
    browserEnv = configureTrust(root, cert, key, env);
    args.push('--disable-features=HttpsUpgrades');
  } else {
    execFileSync('openssl', ['req','-new','-x509','-newkey','rsa:2048','-nodes','-days','1',
      '-subj','/CN=sag.test','-addext','subjectAltName=DNS:sag.test','-keyout',key,'-out',cert],
      {stdio:'ignore'});
    const pin = createHash('sha256').update(new X509Certificate(fs.readFileSync(cert))
      .publicKey.export({type:'spki',format:'der'})).digest('base64');
    args.push('--ignore-certificate-errors-spki-list='+pin);
  }
  const server = spawn(binary,[...cli,'serve','--host','127.0.0.1','--port',String(port),
    '--origin',origin,'--tls-cert',cert,'--tls-key',key],{env,stdio:'inherit'});
  let browser;
  try {
    browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH, args, env:browserEnv});
    const page = await browser.newPage({locale:'zh-CN',viewport:{width:1280,height:900}});
    const violations = [];
    await page.exposeFunction('recordViolation', directive=>violations.push(directive));
    await page.addInitScript(()=>document.addEventListener('securitypolicyviolation',
      e=>window.recordViolation(e.violatedDirective)));
    page.setDefaultTimeout(12000);
    let response;
    for(let i=0;i<40 && !response;i++){
      try { response = await page.goto(origin); }
      catch(error){ if(!error.message.includes('ERR_CONNECTION_REFUSED')) throw error; await pause(150); }
    }
    assert.equal(response.headers()['strict-transport-security'],'max-age=31536000');
    if (process.env.CERTUTIL) await checkUpgrade(page, origin);
    await page.getByLabel('账号',{exact:true}).fill('owner');
    await page.getByLabel('口令',{exact:true}).fill(password);
    await page.getByRole('button',{name:'登录',exact:true}).click();
    await page.getByLabel('知识库',{exact:true}).selectOption(tenant);
    const library = page.getByRole('region',{name:'文件列表'});
    await page.locator('#workspace-sidebar').getByRole('button',{name:'创建文件夹',exact:true}).click();
    const dialog = page.getByRole('dialog',{name:'创建文件夹'});
    await dialog.getByRole('textbox',{name:'文件夹名称'}).fill('展示');
    await dialog.getByRole('button',{name:'创建',exact:true}).click();
    await library.getByRole('heading',{name:'展示',exact:true}).waitFor();
    async function upload(name,mimeType,source){
      const ready = page.waitForEvent('filechooser');
      await library.getByRole('button',{name:'上传文件',exact:true}).click();
      await (await ready).setFiles({name,mimeType,buffer:Buffer.from(source)});
      const entry = library.getByRole('button',{name,exact:true});
      if(name.endsWith(".md")) await page.waitForFunction(name=>[...document.querySelectorAll(".simple-file-entry")].some(row=>row.textContent.includes(name) && !row.classList.contains("unindexed")),name);
      await entry.click();
    }
    await upload('样例.md','text/markdown','# 工作台\n\nP11CheckMarker\n\n```mermaid\ngraph TD\nA-->B\n```\n');
    await page.locator('#rich-editor .mermaid-diagram svg').first().waitFor();
    await page.getByTitle('返回文件夹',{exact:true}).click();
    await upload('样例.html','text/html','<!doctype html><h1>静态样例</h1><img src="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=">');
    const doc = page.frameLocator('iframe.html-document');
    await doc.getByText('静态样例').waitFor();
    await doc.locator('img').evaluate(img=>img.decode());
    await page.evaluate(async()=>{
      const face = [...document.fonts].find(f=>f.family.includes('KaTeX'));
      if(!face) throw Error('Missing math font');
      await face.load();
    });
    await page.keyboard.press("Escape");
    await page.locator('.workspace-switch').getByRole('button',{name:/^搜索/}).click();
    await page.getByRole('textbox',{name:'搜索关键词'}).fill('P11CheckMarker');
    await page.getByRole('button',{name:'搜索文件',exact:true}).click();
    await page.locator('.search-results').getByText(/样例\.md/).first().waitFor();
    assert.deepEqual(violations,[]);
    console.log('PASS',browser.version(),'domain HSTS header, login, upload, Markdown, Mermaid, HTML, image, font, search, no CSP violations');
  } finally {
    await browser?.close();
    if(server.exitCode===null && server.signalCode===null){server.kill();await once(server,'exit');}
  }
}
const root = fs.mkdtempSync('/tmp/sag-p11-');
run(root).catch(error=>{console.error(error);process.exitCode=1;})
  .finally(()=>fs.rmSync(root,{recursive:true,force:true}));
