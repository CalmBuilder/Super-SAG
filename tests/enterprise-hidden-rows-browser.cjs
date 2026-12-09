// Exercise the existing file-settings switch in a real browser against an isolated server.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const {chromium} = require('playwright-core');

async function main() {
  const {url, cookie, expected, target} = JSON.parse(fs.readFileSync(0, 'utf8'));
  const browser = await chromium.launch({
    ...(process.env.CHROMIUM_PATH ? {executablePath:process.env.CHROMIUM_PATH} : {}),
    args: ['--no-sandbox', '--no-proxy-server'],
  });
  try {
    const context = await browser.newContext({locale: 'zh-CN', viewport: {width: 1280, height: 900}});
    const separator = cookie.indexOf('=');
    await context.addCookies([{name: cookie.slice(0, separator), value: cookie.slice(separator + 1), url}]);
    const page = await context.newPage();
    page.setDefaultTimeout(30000);
    await page.goto(url);
    await page.getByRole('button', {name: '设置', exact: true}).click();
    const dialog = page.getByRole('dialog', {name: '设置'});
    await dialog.getByRole('button', {name: '文件设置', exact: true}).click();
    const setting = dialog.getByRole('switch', {name: '筛选数据是否索引'});
    assert.equal(await setting.getAttribute('aria-checked'), String(expected));
    if (target !== null) {
      if (target !== expected) await setting.click();
      await dialog.getByRole('button', {name: '保存设置', exact: true}).click();
      await dialog.waitFor({state: 'hidden', timeout: 90000});
    }
  } finally {
    await browser.close();
  }
}
main().catch(error => { console.error(error.stack); process.exitCode = 1; });
