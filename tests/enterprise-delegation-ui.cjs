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
 assert.equal((await page.context().request.post(origin+'/enterprise/logout',{headers:{Origin:origin},data:{}})).status(),200);
 await page.goto(origin);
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
 await admin.getByLabel('应用名称',{exact:true}).fill('Fixture');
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
 await button(admin,'注册').click();
 await admin.locator('.access code').waitFor();
 await button(admin,'隐藏').click();
 await admin.locator('.access code').waitFor({state:'detached'});
 await button(nav,'应用授权').click();
 const row=admin.locator('.access article').filter({hasText:'Fixture'});
 await button(row,'启用').click();
 await button(row,'关闭').waitFor();
 const directory=admin.locator('.access select').first();
 const option=directory.locator('option').filter({hasText:'Fixture'}).first();
 await directory.selectOption(await option.getAttribute('value'));
 await button(admin,'允许授权应用使用').click();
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
 const {request_id}=await r.json();
 assert.equal((await page.context().request.get(business+'/return?state=invalid&code=bad')).status(),403);
 await page.locator('.access input[aria-label="申请编号"]').fill(request_id);
 await button(page,'查看申请').click();
 await page.getByText('财务部 / 制度',{exact:false}).waitFor();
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
 await en.close();
 assert.deepEqual(errors,[]);
}
(async()=>{
 const browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH,headless:true});
 try{await main(browser);console.log('Chromium',browser.version())}finally{await browser.close()}
})().catch(err=>{console.error(err.message.replace(/\?.*/g,'').slice(0,350),err.stack.split('\n').filter(x=>x.includes('at ')).slice(-3));process.exitCode=1});
