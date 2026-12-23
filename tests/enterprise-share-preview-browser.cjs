// Use a real login, then call the control endpoints until the sharing UI lands.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const {chromium} = require('playwright-core');
const {origin,password,finance,tech,route,full,limited,folder_id,organization_id} = JSON.parse(fs.readFileSync(0,'utf8'));

(async()=>{
  const browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH,args:['--no-proxy-server']});
  try {
    const sessions=folder_id ? [['owner',finance]] : [['owner',finance,full],['employee',finance,limited],['employee',tech,null]];
    for(const [login,tenant,expected] of sessions) {
      const page=await browser.newPage({locale:'zh-CN'});
      page.setDefaultTimeout(12000);
      await page.goto(origin);
      await page.locator('#enterprise-user').fill(login);
      await page.locator('#enterprise-password').fill(password);
      await page.locator('.login-card button.primary').click();
      const [changed]=await Promise.all([
        page.waitForResponse(r=>r.url().endsWith('/enterprise/switch')),
        page.locator('#enterprise-tenant').selectOption(tenant),
      ]);
      const state=await changed.json();
      assert.equal(state.tenant_id,tenant);
      await page.getByRole('button',{name:'企业管理',exact:true}).waitFor();
      if (folder_id) {
        const result = await page.evaluate(async ({tenant,version,route,folder_id,organization_id})=>{
          async function request(path,body) {
            const headers={'X-Sag-Tenant':tenant,'X-Sag-Scope':String(version)};
            if(body) headers['Content-Type']='application/json';
            const response=await fetch('/enterprise/'+path,{
              method:body?'POST':'GET',headers,body:JSON.stringify(body),
            });
            if(!response.ok) throw new Error(path+' '+response.status);
            return response.json();
          }
          const stages=[];
          let receipt;
          for(const action of ['apply','confirm','revoke']){
            const {acl_version,organization_version,folder_ids,recipients}=await request(route);
            const body={operation_id:crypto.randomUUID(),action,acl_version,organization_version};
            if(action==='apply') Object.assign(body,{folder_id,organization_id});
            else Object.assign(body,receipt);
            if(action==='confirm') Object.assign(body,{folder_ids,recipient_ids:recipients.map(r=>r.tenant_id)});
            receipt=await request('folder/shares',body);
            const {shares}=await request('folder/shares?organization_id='+organization_id);
            stages.push([receipt.version,...shares.map(r=>r.state)]);
          }
          return stages;
        },{tenant,version:state.scope_version,route,folder_id,organization_id});
        assert.deepEqual(result,[[1,'pending'],[2,'active'],[3]]);
        await page.close();
        continue;
      }
      const result=await page.evaluate(async({route,tenant,version})=>{
        const response=await fetch('/enterprise/'+route,{headers:{'X-Sag-Tenant':tenant,'X-Sag-Scope':String(version)}});
        return {code:response.status,body:await response.json()};
      },{route,tenant,version:state.scope_version});
      assert.equal(result.code,expected?200:404);
      if(expected)assert.deepEqual(result.body,expected);
      await page.close();
    }
    console.log('PASS Chromium',browser.version(),folder_id?'apply, confirm and withdraw through authenticated browser requests':'preview owner, manager and same employee in another department');
  } finally {await browser.close();}
})().catch(error=>{console.error(error.stack);process.exitCode=1});
