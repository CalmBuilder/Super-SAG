// Run through enterprise-organizations-e2e.py --browser. Only synthetic accounts and files.
const {chromium}=require('playwright-core');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const {origin,password,admin,finance,tech}=JSON.parse(fs.readFileSync(0,'utf8'));
const button=(page,name)=>page.getByRole('button',{name,exact:true});
const text=(page,name)=>page.getByText(name,{exact:true});
const errors=[];
async function shot(page,name){
 if(!process.env.SAG_ORG_SCREENSHOTS)return;
 await page.evaluate(()=>document.fonts.ready);
 assert.equal(await page.locator('.management code').count(),0);
 await page.screenshot({path:path.join(process.env.SAG_ORG_SCREENSHOTS,name+'.png')});
}
async function run(){
 const browser=await chromium.launch({headless:true,...(process.env.CHROMIUM_PATH?{executablePath:process.env.CHROMIUM_PATH}:{}),args:['--no-sandbox','--no-proxy-server']});
 try{
  async function sign(tenant,user='owner',locale='zh-CN'){
   const context=await browser.newContext({locale,viewport:{width:1366,height:768},reducedMotion:'reduce'});
   const page=await context.newPage();
   page.setDefaultTimeout(8000);
   page.on('pageerror',e=>errors.push(e.name+' '+e.message.slice(0,100)));
   await page.goto(origin);
   await page.locator('#enterprise-user').fill(user);
   await page.locator('#enterprise-password').fill(password);
   await page.locator('.login-card button.primary').click();
   await page.locator('#enterprise-tenant').selectOption(tenant);
   await page.getByRole('button',{name:/^(企业管理|Enterprise management)$/}).waitFor();
   if(tenant===admin&&locale==='zh-CN'){
    await page.locator('.workspace-switch').getByRole('button',{name:'问答',exact:true}).click();
    await page.locator('.composer textarea').waitFor();
   }
   return page;
  }
  async function open(page){
   await button(page,'企业管理').click();
   await page.getByRole('main',{name:'企业管理'}).waitFor();
   assert.equal(await page.getByRole('dialog').count(),0);
  }
  const lead=await sign(admin);
  const draft='验证管理页面返回后保留这段草稿';
  await lead.locator('.composer textarea').fill(draft);
  await open(lead);
  await button(lead,'创建组织').click();
  await lead.getByLabel('公司名称',{exact:true}).fill('星河设计院');
  await button(lead,'确认创建').click();
  const code=await lead.locator('.management code').innerText();
  assert.match(code,/^[0-9a-f]{16}$/);
  assert(!lead.url().includes(code));
  assert(!(await lead.evaluate(()=>JSON.stringify([localStorage,sessionStorage]))).includes(code));
  const approval=lead.getByRole('switch',{name:'加入需要审批'});
  await approval.click();
  await lead.locator('.management code').waitFor({state:'detached'});
  await lead.locator('.management [role=switch][aria-checked=true]').waitFor();
  const department=await sign(finance);
  await open(department);
  async function preview(page){
   await button(page,'加入组织').click();
   await page.getByLabel('邀请码',{exact:true}).fill(code);
   await button(page,'预览').click();
   await text(page,'星河设计院').waitFor();
  }
  await preview(department);
  await button(department,'提交申请').click();
  await text(department,'加入申请已提交。').waitFor();
  await button(lead,'刷新').click();
  await button(lead,'批准').waitFor();
  await shot(lead,'organization-review');
  await button(lead,'最终角色').click();
  await lead.getByRole('option',{name:'管理员',exact:true}).click();
  await button(lead,'批准').click();
  await button(lead,'移除部门').waitFor();
  await button(department,'刷新').click();
  await button(department,'重新发码').waitFor();
  await approval.click();
  await lead.locator('.management [role=switch][aria-checked=false]').waitFor();
  // Outdated role/version must not be replayed without confirmation.
  await button(department,'重新发码').click();
  await department.getByRole('alert').filter({hasText:'重新确认'}).waitFor();
  await button(department,'刷新').click();
  await button(department,'退出组织').click();
  await button(department,'取消').click();
  const engineering=await sign(tech);
  await open(engineering);
  await preview(engineering);
  await button(engineering,'确认加入').click();
  await text(engineering,'已加入组织。').waitFor();
  await button(engineering,'退出组织').waitFor();
  assert.equal(await button(engineering,'重新发码').count(),0);
  const reader=await sign(tech,'employee');
  await open(reader);
  await text(reader,'星河设计院').waitFor();
  for(const name of ['用户管理','成员管理','创建组织','重新发码','退出组织','批准'])
   assert.equal(await button(reader,name).count(),0,name);
  await button(reader,'目录授权').click();
  await text(reader,'当前部门暂无可访问的目录。').waitFor();
  await button(lead,'刷新').click();
  await lead.locator('main .setting-row').filter({hasText:'技术部'}).waitFor();
  await lead.mouse.move(2,2);
  await shot(lead,'organizations');
  await button(department,'目录授权').click();
  const folder=department.locator('section.setting-row,div.setting-row').filter({hasText:'部门资料'});
  await button(folder,'目录授权').click();
  await department.getByLabel('授权对象',{exact:true}).waitFor();
  assert.equal(await department.getByRole('dialog').count(),0);
  const saved=department.waitForResponse(r=>r.url().endsWith('/enterprise/folder/permissions')&&r.request().method()==='POST');
  await button(department,'保存').click();
  assert.equal((await saved).status(),200);
  await button(folder,'目录授权').waitFor();
  await lead.setViewportSize({width:390,height:844});
  await button(lead,'管理分类').waitFor();
  assert(await lead.evaluate(()=>[...document.querySelectorAll('main.management,.settings-content,.setting-row')].every(e=>e.scrollWidth<=e.clientWidth+1)));
  await shot(lead,'organizations-mobile');
  await lead.setViewportSize({width:1366,height:768});
  const row=lead.locator('.setting-row').filter({hasText:'财务部'});
  await button(row,'移除部门').click();
  await button(row,'确认').click();
  await row.waitFor({state:'detached'});
  await button(lead,'返回上一层').click();
  assert.equal(await lead.locator('.composer textarea').inputValue(),draft);
  await button(lead,'切换租户').click();
  await button(lead,'成员管理').click();
  await button(lead,'发送邀请').waitFor();
  await lead.goBack();
  await lead.locator('.composer textarea').waitFor();
  assert.equal(await lead.locator('.composer textarea').inputValue(),draft);
  // Delay a real response from Engineering until the same session has switched to Finance.
  await button(reader,'组织').click();
  await text(reader,'星河设计院').waitFor();
  const peer=await reader.context().newPage();
  peer.setDefaultTimeout(8000);
  await peer.goto(origin);
  await button(peer,'切换租户').click();
  let hold;
  const held=new Promise(resolve=>{hold=resolve});
  await reader.route('**/enterprise/organizations',async route=>{
   hold({route,response:await route.fetch()});
  },{times:1});
  await button(reader,'刷新').click();
  const pending=await held;
  assert(pending.response.ok());
  const cancelled=reader.waitForEvent('requestfailed',{predicate:r=>r===pending.route.request()});
  assert((await pending.response.text()).includes('星河设计院'));
  await peer.locator('#enterprise-tenant').selectOption(finance);
  await peer.locator('.tenant-switch').filter({hasText:'财务部'}).waitFor();
  await reader.bringToFront();
  await reader.locator('#enterprise-tenant').waitFor();
  assert.equal(await reader.locator('main.management').count(),0);
  await reader.locator('#enterprise-tenant').selectOption(finance);
  await reader.locator('.tenant-switch').filter({hasText:'财务部'}).waitFor();
  await open(reader);
  await text(reader,'当前部门尚未加入组织。').waitFor();
  // Switching departments aborts the outgoing scope before a late reply can reach its panel.
  await pending.route.fulfill({response:pending.response});
  assert.match((await cancelled).failure().errorText,/ABORTED|CANCELLED/);
  await reader.evaluate(()=>new Promise(done=>requestAnimationFrame(()=>requestAnimationFrame(done))));
  assert.equal(await text(reader,'星河设计院').count(),0);
  await text(reader,'当前部门尚未加入组织。').waitFor();
  console.log('PASS same-session switch to Finance, delayed Engineering organization response discarded');
  await peer.close();
  await button(engineering,'刷新').click();
  await button(engineering,'退出组织').click();
  await button(engineering,'确认').click();
  await text(engineering,'当前部门尚未加入组织。').waitFor();
  if(process.env.SAG_ORG_SCREENSHOTS){
   const english=await sign(admin,'owner','en-US');
   if(await button(english,'设置').count()){
    await button(english,'设置').click();
    await button(english,'界面语言').click();
    await english.getByRole('option',{name:'English',exact:true}).click();
    await button(english,'Save settings').click();
    await english.getByRole('dialog').waitFor({state:'hidden'});
   }
   await button(english,'Enterprise management').click();
   await english.locator('main .setting-row').filter({hasText:'行政部'}).last().waitFor();
   await english.mouse.move(2,2);
   await english.locator('#notice').waitFor({state:'hidden',timeout:12000});
   await shot(english,'organizations-en');
   await english.close();
  }
  assert.deepEqual(errors,[]);
  console.log('PASS Chromium',browser.version(),'organization admission, role review, stale write, direct join, employee limits, mobile, removal, exit, return and draft');
 }finally{await browser.close()}
}
run().catch(e=>{console.error(e.stack.split('\n').filter(x=>!x.includes('fill(')).slice(0,9).join('\n'));process.exitCode=1});
