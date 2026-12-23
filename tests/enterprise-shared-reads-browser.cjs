// The UI for selecting shared materials is scheduled for P2-10 step 4.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const {chromium} = require('playwright-core');
const {origin,password,tech,remote,cid} = JSON.parse(fs.readFileSync(0,'utf8'));

(async()=>{
  const browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH,args:['--no-proxy-server']});
  try {
    const page=await browser.newPage({locale:'zh-CN'});
    page.setDefaultTimeout(12000);
    await page.goto(origin);
    await page.locator('#enterprise-user').fill('owner');
    await page.locator('#enterprise-password').fill(password);
    await page.locator('.login-card button.primary').click();
    const [changed]=await Promise.all([
      page.waitForResponse(r=>r.url().endsWith('/enterprise/switch')),
      page.locator('#enterprise-tenant').selectOption(tech),
    ]);
    const state=await changed.json();
    assert.equal(state.tenant_id,tech);
    await page.getByRole('button',{name:'企业管理',exact:true}).waitFor();
    const result=await page.evaluate(async({tech,version,remote,cid})=>{
      async function get(path,body) {
        const headers={'X-Sag-Tenant':tech,'X-Sag-Scope':String(version)};
        if(body) headers['Content-Type']='application/json';
        const response=await fetch('/enterprise/'+path,{headers,method:body?'POST':'GET',body:JSON.stringify(body)});
        if(!response.ok)throw new Error(path+' '+response.status);
        return response.json();
      }
      const {files}=await get('shared');
      const {hits}=await get('search',{query:'FinanceOnly827',mode:'quick',scope:[remote]});
      const {turns}=await get('chat?conversation_id='+cid);
      const source=turns[0].citations[0];
      const doc=await get('file/preview?'+new URLSearchParams({
        file_id:source.file_id,revision:source.revision,indexed_sha256:source.indexed_sha256,
      }));
      return [files.length,files[0].file_id,hits[0].file_id,doc.file_id,doc.body.includes('FinanceOnly827')];
    },{tech,remote,cid,version:state.scope_version});
    assert.deepEqual(result,[1,remote,remote,remote,true]);
    console.log('PASS Chromium',browser.version(),'shared list, quick search, history and cited original text');
  } finally {await browser.close();}
})().catch(error=>{console.error(error.stack);process.exitCode=1});
