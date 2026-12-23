const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const {spawn,execFileSync}=require('node:child_process');
const {randomUUID,createHash}=require('node:crypto');
const {createServer}=require('node:net');
const {once}=require('node:events');
const {chromium}=require('playwright-core');
const binary=path.resolve(process.env.SAG_TEST_BINARY||'src-tauri/bin/development/sag');
const stage=fs.mkdtempSync('/tmp/super-sag-v18-platform-check-');
const data=path.join(stage,'data');
const pass=randomUUID();
const report=[];
function cli(args,input){return execFileSync(binary,['enterprise','--data-dir',data,...args],{input,encoding:'utf8',stdio:['pipe','pipe','pipe'],timeout:30000}).trim();}
async function port(){const s=createServer();s.listen(0,'127.0.0.1');await once(s,'listening');const n=s.address().port;await new Promise(r=>s.close(r));return n;}
async function wait(url){for(let i=0;i<100;i++){if(await fetch(url).then(r=>r.ok).catch(()=>false))return;await new Promise(r=>setTimeout(r,100))}throw Error('service unavailable')}
class Session{
 constructor(url,cookie,state){this.url=url;this.cookie=cookie;this.state=state}
 async req(route,body,scoped=false){
  const headers={Cookie:this.cookie,Origin:this.url};if(scoped){headers['X-Sag-Tenant']=this.state.tenant_id;headers['X-Sag-Scope']=String(this.state.scope_version)}
  if(body!==undefined)headers['Content-Type']='application/json';
  const r=await fetch(this.url+'/enterprise/'+route,{method:body===undefined?'GET':'POST',headers,...(body===undefined?{}:{body:JSON.stringify(body)})});
  return {status:r.status,value:await r.json()};
 }
 async select(tenant_id){const r=await this.req('switch',{tenant_id,scope_version:this.state.scope_version});assert.equal(r.status,200,JSON.stringify(r.value));this.state=r.value;}
}
async function sign(url,login){const r=await fetch(url+'/enterprise/login',{method:'POST',headers:{Origin:url,'Content-Type':'application/json'},body:JSON.stringify({login,password:pass})});assert.equal(r.status,200);return new Session(url,r.headers.get('set-cookie').split(';')[0],await r.json())}
async function main(){
 const alpha=cli(['init','--login','owner','--tenant','测试甲','--password-stdin','--system-admin'],pass+'\n').split(' ').at(-1);
 cli(['add-user','--login','ordinary-owner','--password-stdin'],pass+'\n');
 const gamma=randomUUID();cli(['add-tenant','--tenant-id',gamma,'--tenant','测试丙','--owner','ordinary-owner']);
 const url='http://127.0.0.1:'+await port();
 const log=fs.openSync(path.join(stage,'server.log'),'w',0o600);
 const server=spawn(binary,['enterprise','--data-dir',data,'serve','--port',url.split(':').at(-1)],{stdio:['ignore',log,log]});fs.closeSync(log);
 let browser;
 try{
  await wait(url);
  const admin=await sign(url,'owner'),ordinary=await sign(url,'ordinary-owner');
  assert.equal(admin.state.is_system_admin,true);assert.equal(ordinary.state.is_system_admin,false);
  assert.equal((await ordinary.req('platform/users')).status,403);
  assert.equal((await ordinary.req('platform/tenants',{tenant_id:randomUUID(),name:'越权',owner:'ordinary-owner'})).status,403);
  const users=(await admin.req('platform/users')).value;
  const freeze=login=>admin.req('platform/user/state',{login,enabled:false,session_version:users.find(u=>u.login===login).session_version});
  assert.equal((await freeze('owner')).value.error.code,'last_system_admin');
  assert.equal((await freeze('ordinary-owner')).value.error.code,'owner_required');
  report.push('系统管理员显式授权，普通 Owner 被拒绝，最后管理员及租户 Owner 受保护');
  browser=await chromium.launch({headless:true,...(process.env.CHROMIUM_PATH ? {executablePath:process.env.CHROMIUM_PATH} : {}),args:['--no-sandbox','--no-proxy-server']});
  const page=await browser.newPage({locale:'zh-CN',viewport:{width:1280,height:900},reducedMotion:'reduce'});page.setDefaultTimeout(10000);
  await page.goto(url);await page.getByLabel('账号',{exact:true}).fill('owner');await page.getByLabel('口令',{exact:true}).fill(pass);
  await page.getByRole('button',{name:'登录',exact:true}).click();
  await page.getByRole('button',{name:'系统管理',exact:true}).click();
  let panel=page.getByRole('main',{name:'企业管理'});
  assert.equal(await panel.getByLabel('初始口令').count(),0);
  await panel.getByRole('button',{name:'开通用户',exact:true}).click();
  await panel.getByLabel('账号',{exact:true}).fill('village-owner');
  await panel.getByLabel('初始口令',{exact:true}).fill(pass);
  await panel.getByRole('button',{name:'开通用户',exact:true}).click();
  await panel.getByText('village-owner',{exact:true}).waitFor();
  await panel.getByRole('button',{name:'开通用户',exact:true}).click();
  await panel.getByLabel('账号',{exact:true}).fill('village-reader');
  await panel.getByLabel('初始口令',{exact:true}).fill(pass);
  await panel.getByRole('button',{name:'开通用户',exact:true}).click();
  await panel.getByText('village-reader',{exact:true}).waitFor();
  const reader=await sign(url,'village-reader');
  const readerRow=panel.locator('.setting-row').filter({hasText:'village-reader'});
  await readerRow.getByRole('button',{name:'冻结',exact:true}).click();
  await panel.getByRole('button',{name:'确认冻结',exact:true}).click();
  await readerRow.getByText('已冻结',{exact:true}).waitFor();
  assert.equal((await reader.req('session')).status,401);
  await readerRow.getByRole('button',{name:'解冻',exact:true}).click();
  await panel.getByRole('button',{name:'确认解冻',exact:true}).click();
  await readerRow.getByText('已启用',{exact:true}).waitFor();
  assert.equal((await reader.req('session')).status,401);
  await sign(url,'village-reader');
  report.push('网页冻结和解冻用户，旧会话失效且重新登录可用');
  await panel.getByRole('button',{name:'租户管理',exact:true}).click();
  await panel.getByLabel('租户名称',{exact:true}).fill('测试乙');
  await panel.locator('select').selectOption({label:'village-owner'});
  await panel.getByRole('button',{name:'创建租户',exact:true}).click();
  await panel.getByText('测试乙',{exact:true}).waitFor();
  await page.screenshot({path:path.join(stage,'tenant-management.png')});
  const listed=await admin.req('platform/tenants');
  const beta=listed.value.find(t=>t.name==='测试乙');assert(beta);assert.equal(beta.owner,'village-owner');
  assert.equal((await admin.req('switch',{tenant_id:beta.id,scope_version:admin.state.scope_version})).status,403);
  const newOwner=await sign(url,'village-owner');await newOwner.select(beta.id);
  const row=panel.locator('.setting-row').filter({hasText:'测试乙'});
  await row.getByRole('button',{name:'暂停',exact:true}).click();
  await panel.getByRole('button',{name:'确认暂停'}).click();
  await row.getByText('已暂停',{exact:false}).waitFor();
  assert.notEqual((await newOwner.req('workspace',undefined,true)).status,200);
  await row.getByRole('button',{name:'恢复',exact:true}).click();
  await row.getByText('已启用',{exact:false}).waitFor();
  report.push('真实浏览器未选租户时开通账号、创建租户并暂停恢复；无成员身份管理员不能进入资料');
  await panel.getByRole('button',{name:'返回上一层',exact:true}).click();
  await page.getByLabel('知识库',{exact:true}).selectOption({label:'测试甲'});
  await page.getByRole('button',{name:'企业管理',exact:true}).click();
  await panel.getByRole('heading',{name:'组织',exact:true}).waitFor();
  assert.equal(await panel.locator('nav').getByRole('button',{name:'用户管理',exact:true}).count(),1);
  assert.equal(await panel.locator('nav').getByRole('button',{name:'租户管理',exact:true}).count(),1);
  await panel.getByRole('button',{name:'成员管理',exact:true}).click();
  await panel.getByRole('button',{name:'发送邀请'}).waitFor();
  await panel.getByRole('button',{name:'目录授权',exact:true}).click();
  await panel.getByText('当前部门暂无可访问的目录。').waitFor();
  await page.goBack();
  await page.getByRole('button',{name:'设置',exact:true}).click();
  const preferences=page.getByRole('dialog',{name:'设置'});
  await preferences.getByRole('button',{name:'外观',exact:true}).click();
  assert.equal(await preferences.getByText('用户管理',{exact:true}).count(),0);
  await preferences.getByRole('button',{name:'保存设置',exact:true}).click();
  await preferences.waitFor({state:'hidden'});
  report.push('独立企业管理页、浏览器返回及个人设置保存');
  const mobile=await browser.newPage({locale:'zh-CN',viewport:{width:390,height:844},reducedMotion:'reduce'});
  mobile.setDefaultTimeout(10000);await mobile.goto(url);
  await mobile.getByLabel('账号',{exact:true}).fill('owner');await mobile.getByLabel('口令',{exact:true}).fill(pass);
  await mobile.getByRole('button',{name:'登录',exact:true}).click();
  await mobile.getByRole('button',{name:'系统管理',exact:true}).click();
  const mobilePanel=mobile.getByRole('main',{name:'企业管理'});
  await mobile.screenshot({path:path.join(stage,'mobile-before.png')});
  await mobilePanel.getByRole('button',{name:'管理分类'}).click();
  await mobile.getByRole('option',{name:'租户管理'}).click();
  await mobilePanel.getByLabel('租户名称',{exact:true}).waitFor();
  assert(await mobile.evaluate(()=>document.documentElement.scrollWidth<=innerWidth));
  await mobile.screenshot({path:path.join(stage,'tenant-management-mobile.png')});
  report.push('手机视口可在企业管理中切换到租户管理');
  if(process.env.SAG_TEST_REPORT)fs.writeFileSync(process.env.SAG_TEST_REPORT,JSON.stringify({
   candidate_sha256:createHash('sha256').update(fs.readFileSync(binary)).digest('hex'),
   source:'synthetic',checks:report,cleanup:'temporary instance removed'},null,2)+'\n');
  console.log('PASS: 系统管理员网页开户、冻结和租户管理；旧会话隔离。');
 }finally{if(browser)await browser.close();if(server.exitCode===null){server.kill('SIGTERM');await once(server,'close')}
  fs.rmSync(stage,{recursive:true,force:true})}
}
main().catch(e=>{console.error(e.stack);process.exitCode=1});
