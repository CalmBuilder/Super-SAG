const assert=require('node:assert/strict');
const fs=require('node:fs');
const {createHash,X509Certificate}=require('node:crypto');
const {chromium}=require('playwright-core');

async function main(){
 let raw='';for await(const chunk of process.stdin)raw+=chunk;
 const {password,origin,tenant,cert}=JSON.parse(raw);
 const pin=createHash('sha256').update(new X509Certificate(fs.readFileSync(cert))
   .publicKey.export({type:'spki',format:'der'})).digest('base64');
 const browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
  args:['--no-sandbox','--no-proxy-server','--ignore-certificate-errors-spki-list='+pin]});
 try{
  const page=await browser.newPage({locale:'zh-CN'});
  page.setDefaultTimeout(15000);
  const button=name=>page.getByRole('button',{name,exact:true});
  await page.goto(origin);
  await page.locator('#enterprise-user').fill('owner');
  await page.locator('#enterprise-password').fill(password);
  await button('登录').click();
  for(const platform of [true,false]){
   if(!platform){
    await page.locator('#enterprise-tenant').selectOption(tenant);
    await button('切换租户').click();
   }
   await button(platform?'平台审计':'租户审计').click();
   const dialog=page.locator('.audit-dialog');
   await dialog.locator('tbody tr').first().waitFor();
   await dialog.getByLabel('审计动作').fill('batch');
   await button('查询审计').click();
   await dialog.locator('tbody tr').first().waitFor();
   const ids=()=>dialog.locator('tbody tr td:first-child').allTextContents();
   const first=await ids();
   assert.equal(first.length,50);
   await button('下一页').click();
   await dialog.locator('tbody tr td:first-child').first().getByText(first[0],{exact:true}).waitFor({state:'hidden'});
   const second=await ids();
   const [download]=await Promise.all([page.waitForEvent('download'),button('导出全部 CSV').click()]);
   const csv=fs.readFileSync(await download.path(),'utf8');
   assert(!csv.includes('#complete'));
   assert.equal(csv.split('\n')[0].endsWith(',source'),platform);
   const lines=csv.trimEnd().split('\n').slice(1);
   assert.equal(lines.length,platform?100000:5000);
   assert.deepEqual(lines.slice(0,100).map(line=>line.split(',')[0]),[...first,...second]);
   if(!platform)assert(lines.every(line=>line.split(',')[1]===tenant));
   console.log('PASS browser',platform?'platform':'tenant',lines.length);
   await dialog.getByRole('button',{name:'关闭',exact:true}).click();
  }
 }finally{await browser.close()}
}
main().catch(e=>{console.error(e);process.exitCode=1});
