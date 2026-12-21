// Disposable enterprise HTTPS fixture. No credentials are passed in arguments.
const {chromium}=require('playwright-core');
const {createHash,X509Certificate,randomUUID}=require('node:crypto');
const fs=require('node:fs');
const assert=require('node:assert/strict');

async function main(){
 let raw='';for await(const chunk of process.stdin)raw+=chunk;
 const {origin,password,cert}=JSON.parse(raw);
 const pin=createHash('sha256').update(new X509Certificate(fs.readFileSync(cert)).publicKey.export({type:'spki',format:'der'})).digest('base64');
 const browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox','--no-proxy-server','--ignore-certificate-errors-spki-list='+pin]});
 const button=(page,name)=>page.getByRole('button',{name,exact:true});
 const reset=randomUUID(),changed=randomUUID();
 async function signIn(login,secret){
  const page=await browser.newPage({locale:'zh-CN'});
  page.setDefaultTimeout(10000);
  await page.goto(origin);
  await page.locator('#enterprise-user').fill(login);
  await page.locator('#enterprise-password').fill(secret);
  await button(page,'登录').click();
  await button(page,'账号安全').waitFor();
  return page;
 }
 async function submit(page,label,old,next,action){
  const dialog=page.getByRole('dialog',{name:label,exact:true});
  const fields=dialog.locator('input[type=password]');
  await fields.nth(0).fill(old);
  await fields.nth(1).fill(next);
  await fields.nth(2).fill(next);
  const pending=page.waitForResponse(res=>res.url().endsWith(action));
  await button(dialog,label==='账号安全'?'修改口令':'确认重置').click();
  assert.equal((await pending).status(),200);
 }
 try{
  const owner=await signIn('owner',password);
  await button(owner,'系统管理').click();
  const row=owner.locator('.setting-row').filter({hasText:'reader'});
  await button(row,'重置口令').click();
  await submit(owner,'重置口令',password,reset,'/reset-password');
  await owner.getByText(/受控渠道/).waitFor();
  const first=await signIn('reader',reset);
  const second=await signIn('reader',reset);
  await button(first,'账号安全').click();
  await button(first,'注销其他登录').click();
  await first.getByText('其他登录已注销',{exact:true}).waitFor();
  await second.reload();
  await second.locator('#enterprise-user').waitFor();
  await submit(first,'账号安全',reset,changed,'/password/change');
  await first.locator('#enterprise-user').waitFor();
  const latest=await signIn('reader',changed);
  await latest.locator('#enterprise-tenant').selectOption({index:1});
  await button(latest,'切换租户').click();
  await button(latest,'账号安全').click();
  await latest.getByRole('dialog',{name:'账号安全'}).getByText(/当前登录/).waitFor();
  console.log('PASS Chromium reset, two devices, revoke, change, login again and workspace security');
 } finally {await browser.close()}
}
main().catch(e=>{console.error(e.name, e.message.split('\n').filter(line=>!line.includes('fill(')).slice(0,6).join('\n'));process.exitCode=1});
