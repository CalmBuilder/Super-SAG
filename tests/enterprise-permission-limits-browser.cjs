// A real employee browser observes changes made in an independent owner's session.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const {chromium} = require('playwright-core');
const {origin, password, tenant, folder, owner, member} = JSON.parse(fs.readFileSync(0, 'utf8'));
const button = (scope, name) => scope.getByRole('button', {name, exact: true});
const out = process.env.SAG_PERMISSION_SCREENSHOTS;

async function run(browser) {
  const errors = [];
  async function signIn(user) {
    const page = await browser.newPage({locale: 'zh-CN', viewport: {width: 1280, height: 800}, reducedMotion: 'reduce'});
    page.setDefaultTimeout(15000);
    page.on('pageerror', e => errors.push(e.name));
    await page.goto(origin);
    await page.fill('#enterprise-user', user);
    await page.fill('#enterprise-password', password);
    await page.locator('.login-card button.primary').click();
    await page.locator('#enterprise-tenant').selectOption(tenant);
    await button(page, '企业管理').waitFor();
    return page;
  }
  const operator = await signIn('owner');
  const page = await signIn('employee');
  const session = await (await operator.request.get(origin + '/enterprise/session')).json();
  const headers = {Origin: origin, 'X-Sag-Tenant': tenant, 'X-Sag-Scope': String(session.scope_version)};
  async function setLevel(level) {
    const endpoint = origin + '/enterprise/folder/permissions';
    const current = await operator.request.get(endpoint + '?folder_id=' + folder, {headers});
    assert.equal(current.status(), 200);
    const grants = [{member_id: owner, level: 3}];
    if (level) grants.push({member_id: member, level});
    const response = await operator.request.post(endpoint, {headers, data: {
      folder_id: folder, acl_version: (await current.json()).acl_version, custom: true, grants
    }});
    assert.equal(response.status(), 200);
  }
  const sidebar = page.locator('#workspace-sidebar');
  const library = page.getByRole('region', {name: /^(文件列表|网格视图|File list|Grid view)$/});
  const doc = button(library, '报销指南.txt');
  const cn = ['上传文件', '上传文件夹', '创建文件夹', '新建文档'];
  const en = ['Upload file', 'Upload folder', 'Create folder', 'New document'];
  async function readonly(labels, file) {
    await doc.waitFor();
    for (const label of labels) assert.equal(await button(library, label).count(), 0, label);
    assert.equal(await button(sidebar, labels[2]).count(), 0);
    if (out) {
      fs.mkdirSync(out, {recursive: true});
      await page.evaluate(() => document.fonts.ready);
      await library.screenshot({path: path.join(out, file + '.png')});
    }
  }
  await button(sidebar, '财务制度').click();
  await readonly(cn, 'enterprise-readonly');
  await setLevel(2);
  await button(library, cn[0]).waitFor();
  for (const label of cn) assert.equal(await button(library, label).count(), 1, label);
  assert.equal(await button(sidebar, '创建文件夹').count(), 0);
  await setLevel(1);
  await button(library, cn[0]).waitFor({state: 'detached'});
  await button(sidebar, '财务制度').click();
  await readonly(cn, 'enterprise-readonly');
  await button(page, '设置').click();
  await button(page, '界面语言').click();
  await page.getByRole('option', {name: 'English', exact: true}).click();
  await button(page, 'Save settings').click();
  await page.getByRole('dialog').waitFor({state: 'hidden'});
  await button(sidebar, '财务制度').click();
  await readonly(en, 'enterprise-readonly-en');
  await page.setViewportSize({width: 390, height: 844});
  await doc.waitFor();
  for (const label of en) assert.equal(await button(library, label).count(), 0, label);
  await setLevel(0);
  await doc.waitFor({state: 'detached'});
  const extra = await page.evaluate(async id => {
    const user = await (await fetch('/enterprise/session')).json();
    const headers = {'X-Sag-Tenant': user.tenant_id, 'X-Sag-Scope': String(user.scope_version)};
    return (await fetch('/enterprise/files?folder_id=' + id, {headers})).status;
  }, folder);
  assert.equal(extra, 404);
  assert(!((await page.locator('body').innerText()).includes('报销指南.txt')));
  assert.deepEqual(errors, []);
  console.log('PASS Chromium', browser.version(), 'live read/edit/read/none, four controls, root, bilingual, 390px, denied after revocation');
}
(async () => {
  const browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH, headless: true});
  try { await run(browser); } finally { await browser.close(); }
})().catch(e => { console.error(e); process.exitCode = 1; });
