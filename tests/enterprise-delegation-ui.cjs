// Real Chromium, fake identities. Never send application credentials to the browser.
const {chromium}=require('playwright-core');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const {origin,password,tech,business,session,screens,declined,submit}=JSON.parse(fs.readFileSync(0,'utf8'));
const button=(page,name)=>page.getByRole('button',{name,exact:true});
async function capture(page,file){
 if(screens)await page.screenshot({path:path.join(screens,file+'.png'),animations:'disabled'});
}
async function captureMappings(mapping,lang){
 if(!screens||declined)return;
 await mapping.screenshot({
  path:path.join(screens,'enterprise-mappings'+lang+'.png'),animations:'disabled',
  mask:[mapping.locator('p code')],maskColor:'#dedee2',
 });
}
async function access(page){
 await page.locator('#enterprise-tenant').selectOption(tech);
 await button(page,'企业管理').click();
 await button(page.locator('.management nav'),'应用授权').click();
 await button(page,'查看申请').waitFor();
}
async function main(browser){
 const errors=[];
 const staffContext=await browser.newContext({locale:'zh-CN',viewport:{width:1200,height:800}});
 const page=await staffContext.newPage();
 page.on('pageerror',err=>errors.push(err.name));
 page.setDefaultTimeout(8000);
 await page.goto(origin);
 await button(page,'企业统一登录').waitFor();
 await capture(page,'enterprise-sso');
 const statusResponse=()=>page.waitForResponse(r=>r.url()===origin+'/enterprise/auth/status');
 if(declined){
  const [focused]=await Promise.all([statusResponse(),page.evaluate(()=>window.dispatchEvent(new Event('focus')))]);
  assert.equal((await focused.json()).enabled,true);
 }
 const english=await browser.newPage({locale:'en-US',viewport:{width:1200,height:800}});
 await english.goto(origin);
 await button(english,'Enterprise sign-in').waitFor({timeout:5000});
 await capture(english,'enterprise-sso-en');
 await english.close();
 await page.fill('#enterprise-user','employee');
 await page.fill('#enterprise-password',password);
 await page.locator('.login-card button.primary').click();
 await access(page);
 await capture(page,'enterprise-access');
 await page.setViewportSize({width:390,height:844});
 await button(page,'绑定账号').waitFor();
 assert(await page.locator('.access').evaluate(el=>el.scrollWidth<=el.clientWidth+1));
 await page.setViewportSize({width:1200,height:800});
 if(declined){
  assert.equal(await button(page,'应用管理').count(),0);
  assert.equal(await button(page,'允许授权应用使用').count(),0);
  await page.locator('.access input[type=password]').fill('incorrect');
  const [bad]=await Promise.all([page.waitForResponse(r=>r.url()===origin+'/enterprise/auth/oidc/bind'),button(page,'绑定账号').click()]);
  assert.equal(bad.status(),401);
  await page.locator('.access [role=alert]').waitFor();
 }
 await page.locator('.access input[type=password]').fill(password);
 const expectCallback=()=>page.waitForResponse(r=>r.url().startsWith(origin+'/enterprise/auth/oidc/callback'));
 const [bound]=await Promise.all([expectCallback(),button(page,'绑定账号').click()]);
 assert.equal(bound.status(),303);
 await page.locator('#enterprise-tenant').waitFor();
 const [logout,refreshed]=await Promise.all([
  page.waitForResponse(r=>r.url()===origin+'/enterprise/logout'),
  statusResponse(),
  button(page,'退出登录').click(),
 ]);
 assert.equal(logout.status(),200);
 assert.equal((await refreshed.json()).enabled,true);
 await button(page,'企业统一登录').waitFor();
 console.log('PASS identity status refresh on logout without reloading the page');
 const [login]=await Promise.all([expectCallback(),button(page,'企业统一登录').click()]);
 assert.equal(login.status(),303);
 const who=await (await page.context().request.get(origin+'/enterprise/session')).json();
 assert.equal(who.memberships.find(m=>m.tenant_id===tech).state,'active');
 assert.equal(who.memberships.find(m=>m.tenant_id!==tech).state,'invited');
 await access(page);
 await button(page,'解除绑定').waitFor();
 // A separate platform account registers a test client, enables it in
 // the department, grants one local directory and then withdraws the grant.
 const admin=await browser.newPage({locale:'zh-CN',viewport:{width:1200,height:800}});
 admin.setDefaultTimeout(8000);
 admin.on('dialog',d=>d.accept());
 await admin.goto(origin);
 await admin.fill('#enterprise-user','owner');
 await admin.fill('#enterprise-password',password);
 await admin.locator('.login-card button.primary').click();
 await access(admin);
 const nav=admin.locator('.management nav');
 await button(nav,'应用管理').click();
 const demoName=declined?'Fixture':'Travel Forms';
 await admin.getByLabel('应用名称',{exact:true}).fill(demoName);
 await admin.getByLabel('用途',{exact:true}).fill('Demo');
 await admin.getByLabel('固定回调地址',{exact:true}).fill(business+'/return');
 if(declined){
  const appName=admin.getByLabel('应用名称',{exact:true});
  await appName.fill('测'.repeat(101));
  const [bad]=await Promise.all([admin.waitForResponse(r=>r.url()===origin+'/enterprise/platform/apps'&&r.request().method()==='POST'),button(admin,'注册').click()]);
  assert.equal(bad.status(),400);
  await admin.locator('.access [role=alert]').waitFor();
  assert.equal(await admin.locator('.access code').count(),0);
  await appName.fill('Fixture'.padEnd(100,'部'));
 }
 const [registered]=await Promise.all([
  admin.waitForResponse(r=>r.url()===origin+'/enterprise/platform/apps'&&r.request().method()==='POST'),
  button(admin,'注册').click(),
 ]);
 await admin.locator('.access code').waitFor();
 const client=admin.locator('.access article').filter({hasText:demoName});
 assert.equal(await client.locator('.application-id').textContent(),(await registered.json()).id);
 await button(admin,'隐藏').click();
 await admin.locator('.access code').waitFor({state:'detached'});
 const policy=client.locator('.policy');
 const rate=policy.locator('[name=rate]');
 const minutes=policy.locator('[name=minutes]');
 assert.equal(await rate.inputValue(),'0');
 assert.equal(await minutes.inputValue(),'10');
 for(const [field,invalid] of [[rate,'-1'],[rate,'1.5'],[minutes,'0'],[minutes,'721']]){
  await field.fill(invalid);
  assert(!await field.evaluate(el=>el.checkValidity()));
 }
 await rate.fill('240');
 await minutes.fill('15');
 await admin.setViewportSize({width:360,height:800});
 assert(await policy.evaluate(el=>el.scrollWidth<=el.clientWidth+1));
 await button(policy,'保存策略').click();
 await policy.getByText('策略已保存').waitFor();
 assert.equal(await admin.locator('.access code').count(),0);
 await admin.setViewportSize({width:1200,height:800});
 await button(nav,'应用授权').click();
 await button(admin,'查看申请').waitFor();
 await button(nav,'应用管理').click();
 assert.equal(await rate.inputValue(),'240');
 assert.equal(await minutes.inputValue(),'15');
 if(screens&&!declined)await policy.screenshot({path:path.join(screens,'enterprise-policy.png'),animations:'disabled'});
 console.log('PASS application policy defaults, bounds, narrow screen, save, reload and secret hidden');
 await button(nav,'应用授权').click();
 const row=admin.locator('.access article').filter({hasText:demoName});
 await button(row,'启用').click();
 await button(row,'关闭').waitFor();
 const directory=admin.getByLabel('目录',{exact:true});
 const option=directory.locator('option').filter({hasText:demoName}).first();
 await directory.selectOption(await option.getAttribute('value'));
 await button(admin,'允许授权应用使用').click();
 await button(row,'撤回许可').waitFor();
 const mapping=admin.locator('fieldset.mappings');
 const apps=mapping.getByRole('combobox',{name:'已启用应用'});
 const appOption=apps.locator('option').filter({hasText:demoName});
 await apps.selectOption(await appOption.getAttribute('value'));
 await mapping.getByLabel('外部员工编号').fill('Demo-1042');
 await mapping.getByRole('combobox',{name:'部门成员'}).selectOption({label:'owner'});
 await button(mapping,'保存映射').click();
 await mapping.getByText('Demo-1042',{exact:true}).waitFor();
 await button(mapping,'检查 REST').click();
 await mapping.getByText('REST · 权限检查通过',{exact:false}).waitFor();
 await captureMappings(mapping,'');
 await button(mapping,'检查 MCP').click();
 await mapping.getByText('MCP · 暂无可用目录',{exact:false}).waitFor();
 await admin.setViewportSize({width:390,height:844});
 assert(await mapping.evaluate(el=>el.scrollWidth<=el.clientWidth+1));
 await admin.setViewportSize({width:1200,height:800});
 await button(mapping,'解除映射').click();
 await mapping.getByText('Demo-1042',{exact:true}).waitFor({state:'detached'});
 await mapping.getByText('已启用强制映射',{exact:false}).waitFor();
 console.log('PASS mapping setup, REST ready, MCP blocked, mobile layout, removal keeps mapping requirement');
 await button(row,'撤回许可').click();
 await button(row,'撤回许可').waitFor({state:'hidden'});
 await button(row,'关闭').click();
 await button(row,'启用').waitFor();
 await button(nav,'应用管理').click();
 await button(row,'停用').click();
 await button(row,'重新启用并换密钥').waitFor();
 await admin.close();
 if(declined){
  const input=page.locator('.access input[aria-label="申请编号"]');
  const submit=async (label,code)=>{
   const [response]=await Promise.all([page.waitForResponse(r=>r.url()===origin+'/enterprise/access'&&r.request().method()==='POST'),button(page,label).click()]);
   assert.equal(response.status(),code);
  };
  await page.setViewportSize({width:320,height:640});
  await input.fill(declined);
  await submit('查看申请',200);
  await button(page,'同意并返回应用').waitFor();
  assert(await page.locator('.access').evaluate(el=>el.scrollWidth<=el.clientWidth+1));
  await input.fill(declined+'0');
  await button(page,'同意并返回应用').waitFor({state:'hidden'});
  await submit('查看申请',404);
  await page.locator('.access [role=alert]').waitFor();
  assert.equal(await button(page,'同意并返回应用').count(),0);
  await input.fill(declined);
  await submit('查看申请',200);
  await submit('拒绝',200);
  await button(page,'拒绝').waitFor({state:'hidden'});
  await page.setViewportSize({width:1200,height:800});
  console.log('PASS Chrome UI password, role, 100/101 registration, single display, 320px, edited preview, denial');
 }
 const r=await page.context().request.get(business+'/begin',{headers:{'X-Fixture':session}});
 assert(r.ok());
 const {request_id,approval_url}=await r.json();
 assert.equal(approval_url,origin+'/#delegation='+request_id);
 assert.equal((await page.context().request.get(business+'/return?state=invalid&code=bad')).status(),403);
 const actions=[];
 const observe=req=>{
  if(req.url()===origin+'/enterprise/access'&&req.method()==='POST')actions.push(req.postDataJSON().action);
 };
 page.on('request',observe);
 if(declined){
  assert.equal((await page.context().request.post(origin+'/enterprise/logout',{headers:{Origin:origin},data:{}})).status(),200);
 }
 await page.goto(business+'/review');
 const link=page.getByRole('link',{name:'打开授权申请'});
 assert.equal(await link.getAttribute('href'),approval_url);
 await link.click();
 if(declined){
  await page.getByText('请先登录，再核对应用的委托申请。',{exact:true}).waitFor();
  assert.equal(page.url(),origin+'/');
  const [returning]=await Promise.all([expectCallback(),button(page,'企业统一登录').click()]);
  assert.equal(returning.status(),303);
  await page.locator('#enterprise-tenant').selectOption(tech);
 }
 const approval=page.locator('.access article').filter({has:button(page,'同意并返回应用')});
 await approval.getByText('财务部 / 制度 · 测试公司',{exact:false}).waitFor();
 assert.equal(await approval.getByText('第二公司',{exact:false}).count(),0);
 assert.equal(page.url(),origin+'/');
 assert.equal(await page.getByLabel('申请编号',{exact:true}).inputValue(),request_id);
 assert.deepEqual(actions,['preview']);
 assert.equal(await page.evaluate(()=>sessionStorage.getItem('sag.delegation.request')),null);
 page.off('request',observe);
 console.log('PASS employee review link, fragment removed, no automatic approval');
 await approval.getByText('委托有效期 · 10 分钟').waitFor();
 const [callback]=await Promise.all([page.waitForResponse(r=>r.url().startsWith(business+'/return?')),button(page,'同意并返回应用').click()]);
 assert.equal(callback.status(),200);
 assert.deepEqual(await callback.json(),{approved:true});
 assert.equal((await page.context().request.get(callback.url())).status(),403);
 if(submit){
  await page.goto(business+'/form');
  const post=async code=>{
   const [response]=await Promise.all([page.waitForResponse(r=>r.url()===business+'/submit'),button(page,'核验并提交').click()]);
   assert.equal(response.status(),code);
   return response.json();
  };
  assert.deepEqual(await post(200),{days:17});
  await page.getByText('已提交，办理期限 17 个工作日',{exact:true}).waitFor();
  await capture(page,'form-saved');
  const account=await page.context().newPage();
  account.setDefaultTimeout(12000);
  account.on('dialog',d=>d.accept());
  await account.goto(origin);
  const manage=button(account,'企业管理');
  await Promise.race([manage.waitFor(),account.locator('#enterprise-tenant').waitFor()]);
  if(!await manage.isVisible())await account.locator('#enterprise-tenant').selectOption(tech);
  await manage.click();
  await button(account.locator('.management nav'),'应用授权').click();
  const issued=account.locator('.access article').filter({hasText:'报销 · REST'});
  const withdraw=button(issued,'撤销委托');
  await withdraw.click();
  await withdraw.waitFor({state:'detached'});
  assert.deepEqual(await post(403),{denied:'me/knowledge-scopes'});
  await page.getByText('未获授权，未提交',{exact:true}).waitFor();
  await capture(page,'form-denied');
  assert(!((await page.locator('body').innerText()).includes('17 个工作日')));
  console.log('PASS business form, second tab employee revocation, second submission refused');
  await account.close();
 }
 // Capture English on a separate login, before any credentials or request IDs are visible.
 const en=await browser.newPage({locale:'zh-CN',viewport:{width:1200,height:800}});
 en.setDefaultTimeout(8000);
 await en.goto(origin);
 await en.fill('#enterprise-user','owner');
 await en.fill('#enterprise-password',password);
 await en.locator('.login-card button.primary').click();
 await en.locator('#enterprise-tenant').selectOption(tech);
 await button(en,'设置').click();
 await button(en,'界面语言').click();
 await en.getByRole('option',{name:'English',exact:true}).click();
 await button(en,'Save settings').click();
 await en.getByRole('dialog').waitFor({state:'hidden'});
 await button(en,'Enterprise management').click();
 await button(en.locator('.management nav'),'Application access').click();
 await button(en,'Review').waitFor();
 await en.getByText('Settings saved',{exact:true}).waitFor({state:'hidden'});
 await capture(en,'enterprise-access-en');
 if(screens&&!declined){
  en.on('dialog',d=>d.accept());
  const menu=en.locator('.management nav');
  const appRow=en.locator('.access article').filter({hasText:demoName});
  await button(menu,'Applications').click();
  await appRow.locator('.policy').screenshot({path:path.join(screens,'enterprise-policy-en.png'),animations:'disabled'});
  await button(appRow,'Re-enable with new secret').click();
  await button(en,'Hide').click();
  await button(menu,'Application access').click();
  await button(appRow,'Enable').click();
  await button(appRow,'Disable').waitFor();
  const folder=en.getByLabel('Directory',{exact:true});
  await folder.selectOption(await folder.locator('option').filter({hasText:demoName}).first().getAttribute('value'));
  await button(en,'Allow application').click();
  await button(appRow,'Withdraw').waitFor();
  const mapping=en.locator('fieldset.mappings');
  await mapping.getByRole('combobox',{name:'Enabled application'}).selectOption({label:demoName});
  await mapping.getByLabel('External employee ID').fill('Demo-1042');
  await mapping.getByRole('combobox',{name:'Department member'}).selectOption({label:'owner'});
  await button(mapping,'Save mapping').click();
  await button(mapping,'Check REST').click();
  await mapping.getByText('REST · Permissions verified',{exact:false}).waitFor();
  await captureMappings(mapping,'-en');
  await button(appRow,'Disable').click();
  await button(appRow,'Enable').waitFor();
  await button(menu,'Applications').click();
  await button(appRow,'Stop').click();
  await button(appRow,'Re-enable with new secret').waitFor();
  console.log('PASS English mapping and permission check after re-enabling the application');
 }
 await en.close();
 assert.deepEqual(errors,[]);
}
(async()=>{
 const browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH,headless:true});
 try{await main(browser);console.log('Chromium',browser.version())}finally{await browser.close()}
})().catch(err=>{console.error(err.message.replace(/\?.*/g,'').slice(0,350),err.stack.split('\n').filter(x=>x.includes('at ')).slice(-3));process.exitCode=1});
