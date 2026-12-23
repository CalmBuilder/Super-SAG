// Run through enterprise-organizations-e2e.py --handover --browser on disposable accounts.
const {chromium}=require('playwright-core');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const {origin,password,finance,tech,write,ordinary}=JSON.parse(fs.readFileSync(0,'utf8'));
const button=(page,name)=>page.getByRole('button',{name,exact:true});
const panel=page=>page.locator('main.management section.handover');
const member=(page,login)=>page.locator('main.management .member-row').filter({hasText:login});
const checkWidth=async page=>assert(await page.locator('.management,.settings-content,.member-row,.handover,dl').evaluateAll(
 items=>items.length>0&&items.every(el=>el.scrollWidth<=el.clientWidth+1)));
async function run(){
 const browser=await chromium.launch({headless:true,...(process.env.CHROMIUM_PATH?{executablePath:process.env.CHROMIUM_PATH}:{}),args:['--no-sandbox','--no-proxy-server']});
 const errors=[];
 try{
  async function open(login,english=false){
   const context=await browser.newContext({locale:english?'en-US':'zh-CN',viewport:{width:1366,height:768},reducedMotion:'reduce'});
   const page=await context.newPage();
   page.setDefaultTimeout(15000);
   page.on('pageerror',e=>errors.push(e.message.slice(0,120)));
   await page.goto(origin);
   await page.locator('#enterprise-user').fill(login);
   await page.locator('#enterprise-password').fill(password);
   await page.locator('.login-card button.primary').click();
   await page.locator('#enterprise-tenant').selectOption(finance);
   await page.getByRole('button',{name:/^(企业管理|Enterprise management)$/}).waitFor();
   if(!english&&await button(page,'Settings').count()){
    await button(page,'Settings').click();
    await button(page,'Language').click();
    await page.getByRole('option',{name:'简体中文',exact:true}).click();
    await button(page,'保存设置').click();
    await page.getByRole('dialog').waitFor({state:'hidden'});
   }
   if(english&&await button(page,'设置').count()){
    await button(page,'设置').click();
    await button(page,'界面语言').click();
    await page.getByRole('option',{name:'English',exact:true}).click();
    await button(page,'Save settings').click();
    await page.getByRole('dialog').waitFor({state:'hidden'});
   }
   await button(page,english?'Enterprise management':'企业管理').click();
   await page.locator('main.management').waitFor();
   return page;
  }
  async function review(page,english=false){
   await button(page,english?'Manage members':'成员管理').click();
   await button(member(page,'employee'),english?'Handover checklist':'交接清单').click();
   await panel(page).locator('dl').waitFor();
   assert.deepEqual(await panel(page).locator('dd').allTextContents(),['2','1','0','0']);
   assert(!(await panel(page).innerText()).includes('薪资复核'));
   if(english)assert.equal(await panel(page).locator('.summary span').innerText(),'Member');
   await checkWidth(page);
  }
  async function shot(page,suffix){
   if(!process.env.SAG_HANDOVER_SCREENSHOTS)return;
   await page.mouse.move(2,2);
   await page.locator('#notice').waitFor({state:'hidden',timeout:12000});
   await page.evaluate(()=>document.fonts.ready);
   await page.screenshot({path:path.join(process.env.SAG_HANDOVER_SCREENSHOTS,'handover'+suffix+'.png')});
  }
  if(ordinary){
   const first=await open('owner'), second=await open('employee');
   const access=async page=>{
    await button(page.locator('nav.settings-nav'),'目录授权').click();
    await button(page.locator('main.management .setting-row').filter({hasText:'差旅报销'}).first(),'目录授权').click();
    await page.getByLabel('授权对象',{exact:true}).waitFor();
   };
   const reader=page=>page.locator('.access-line').filter({hasText:'applicant · 只读'});
   await access(first);
   await access(second);
   await reader(second).waitFor();
   await button(reader(first),'移除').click();
   const submitted=page=>page.waitForResponse(r=>r.request().method()==='POST'&&r.url().endsWith('/enterprise/folder/permissions'));
   // Pause after the second manager's preflight. Both writes reach the real server.
   let count=0;
   await second.route('**/enterprise/folder/permissions',async route=>{
    count++;
    const saved=submitted(first);
    await button(first,'保存').click();
    const response=await saved;
    assert.equal(response.status(),200);
    assert.equal(response.request().postDataJSON().acl_version,route.request().postDataJSON().acl_version);
    await route.continue();
   });
   const result=submitted(second);
   await button(second,'保存').click();
   assert.equal((await result).status(),409);
   await second.getByText('信息已变化，请重新打开并核对。',{exact:true}).waitFor();
   assert(await button(second,'保存').isDisabled());
   await button(second,'取消').click();
   await access(second);
   assert.equal(await reader(second).count(),0);
   assert.equal(count,1);
   assert.deepEqual(errors,[]);
   console.log('PASS Chromium two managers, revoke after preflight, stale POST 409, no retry, reopened without reader');
   return;
  }
  if(write){
   const group=page=>page.getByRole('group',{name:'确认成员操作'});
   const outdated=page=>page.getByText('信息已变化，请重新打开并核对。',{exact:true});
   const post=(page,path)=>page.waitForResponse(r=>r.url().endsWith('/enterprise/'+path)&&r.request().method()==='POST');
   async function directory(page,en=false){
    const title=en?'Folder access':'目录授权';
    await button(page.locator('nav.settings-nav'),title).click();
    await button(page.locator('main.management .setting-row').filter({hasText:'差旅报销'}).first(),title).click();
    const target=page.getByLabel(en?'Grant access to':'授权对象',{exact:true});
    await target.selectOption({label:'applicant'});
    await page.getByLabel(en?'Folder permission':'目录权限',{exact:true}).selectOption({label:en?'Manage':'管理'});
    await button(page,en?'Add grant':'添加授权').click();
    await page.getByText(en?'New managers can read this folder and subfolders that inherit its permissions.':'新增管理人可读取此目录及继承权限的子目录。',{exact:true}).waitFor();
   }
   // The interface language is shared across sessions of the same account.
   const english=await open('owner',true);
   await directory(english,true);
   await shot(english,'-grant-en');
   await english.close();
   const frontend=await open('owner');
   const stale=await open('owner');
   // Two sessions see the same member. The first promotes then demotes.
   // The original row looks unchanged, but its version must no longer work.
   const oldTab=await open('owner');
   for(const page of [frontend,oldTab]){
    await button(page,'成员管理').click();
    await button(member(page,'reviewer'),'设为管理员').waitFor();
   }
   async function role(page,action,status){
    const result=post(page,'member');
    await button(member(page,'reviewer'),action==='admin'?'设为管理员':'设为成员').click();
    const response=await result;
    assert.equal(response.status(),status);
    const body=response.request().postDataJSON();
    assert.equal(body.action,action);
    assert(Number.isSafeInteger(body.acl_version)&&body.acl_version>0);
    return body.acl_version;
   }
   const initial=await role(frontend,'admin',200);
   assert.equal(await role(frontend,'member',200),initial+1);
   assert.equal(await role(oldTab,'admin',409),initial);
   await outdated(oldTab).waitFor();
   assert.equal(await role(oldTab,'admin',200),initial+2);
   assert.equal(await role(oldTab,'member',200),initial+3);
   await button(member(oldTab,'reviewer'),'设为管理员').waitFor();
   await oldTab.close();
   console.log('PASS two owner sessions, stale promotion rejected, conflict shown, explicit fresh edits succeed');
   const transfer=await open('owner');
   await button(transfer,'成员管理').click();
   await button(member(transfer,'applicant'),'交接所有权').click();
   await panel(transfer).locator('dl').waitFor();
   await directory(stale);
   await directory(frontend);
   await shot(frontend,'-grant');
   const saved=post(frontend,'folder/permissions');
   await button(frontend,'保存').click();
   assert.equal((await saved).status(),200);
   assert((await saved).request().postDataJSON().acl_version>0);
   let replays=0;
   stale.on('request',r=>{if(r.method()==='POST'&&r.url().endsWith('/enterprise/folder/permissions'))replays++});
   await button(stale,'保存').click();
   await outdated(stale).waitFor();
   assert(await button(stale,'保存').isDisabled());
   assert.equal(replays,0);
   const conflict=post(transfer,'member');
   await button(group(transfer),'确认').click();
   assert.equal((await conflict).status(),409);
   await outdated(transfer).waitFor();
   console.log('PASS browser folder save, scope warning, no silent retry, stale folder and owner forms');
   await button(transfer,'成员管理').click();
   await button(member(transfer,'applicant'),'交接所有权').click();
   await panel(transfer).locator('dl').waitFor();
   await checkWidth(transfer);
   const ok=post(transfer,'member');
   await button(group(transfer),'确认').click();
   assert.equal((await ok).status(),200);
   assert.equal((await ok).request().postDataJSON().action,'owner');
   const incoming=await open('applicant');
   await button(incoming,'成员管理').click();
   await member(incoming,'applicant').getByText('applicant · 所有者',{exact:true}).waitFor();
   await button(member(incoming,'reviewer'),'移除').click();
   await panel(incoming).locator('dl').waitFor();
   let submits=0;
   await incoming.route('**/enterprise/member',async route=>{
    submits++;
    const response=await route.fetch();
    assert.equal(response.status(),200);
    await route.abort('failed');
   });
   await button(group(incoming),'确认').click();
   await incoming.getByText('操作结果未确认，请核对清单和审计记录后再操作。',{exact:true}).waitFor();
   assert.equal(await member(incoming,'reviewer').count(),0);
   assert.equal(submits,1);
   const staff=await open('employee');
   await button(staff,'返回上一层').click();
   await button(staff,'切换租户').click();
   await button(staff,'退出知识库').click();
   const exit=post(staff,'member');
   await button(group(staff),'确认').click();
   assert.equal((await exit).status(),200);
   assert.equal((await exit).request().postDataJSON().action,'remove');
   assert.deepEqual(errors,[]);
   console.log('PASS browser transfer, successful removal with lost response, self departure');
   return;
  }
  const owner=await open('owner');
  await button(owner,'用户管理').click();
  await button(owner.locator('main.management .setting-row').filter({hasText:'employee'}),'交接清单').click();
  await panel(owner).getByText('待确认',{exact:true}).waitFor();
  assert.equal(await panel(owner).locator('.entry').count(),3);
  assert.equal(await panel(owner).locator('li').count(),0);
  assert(!/薪资复核|差旅报销/.test(await panel(owner).innerText()));
  await review(owner);
  assert.deepEqual(await panel(owner).locator('li span:first-child').allTextContents(),['差旅报销']);
  await shot(owner,'');
  await owner.setViewportSize({width:390,height:844});
  await button(owner,'管理分类').waitFor();
  await checkWidth(owner);
  await shot(owner,'-mobile');
  await owner.close();
  const admin=await open('applicant');
  await review(admin);
  assert.equal(await panel(admin).locator('li').count(),0);
  assert.equal(await button(member(admin,'owner'),'交接清单').count(),0);
  await admin.close();
  const self=await open('employee');
  assert.equal(await button(self,'成员管理').count(),0);
  await button(self,'我的交接清单').click();
  await panel(self).getByText('薪资复核',{exact:true}).waitFor();
  assert.equal(await panel(self).locator('li').count(),2);
  console.log('PASS platform counts, folder name filtering for owner and admin, member self view, narrow layout');

  // Hold the previous department's real response until a second tab has switched.
  const peer=await self.context().newPage();
  await peer.goto(origin);
  await button(peer,'切换租户').click();
  let hold;
  const captured=new Promise(resolve=>{hold=resolve});
  await self.route('**/enterprise/member/handover?*',async route=>{
   hold({route,response:await route.fetch()});
  },{times:1});
  await button(panel(self),'刷新').click();
  const pending=await captured;
  assert(pending.response.ok()&&(await pending.response.text()).includes('差旅报销'));
  const cancelled=self.waitForEvent('requestfailed',{predicate:req=>req===pending.route.request()});
  await peer.locator('#enterprise-tenant').selectOption(tech);
  await peer.locator('.tenant-switch').filter({hasText:'技术部'}).waitFor();
  await self.bringToFront();
  await self.locator('#enterprise-tenant').waitFor();
  assert.match((await cancelled).failure().errorText,/ABORTED|CANCELLED/);
  await self.locator('#enterprise-tenant').selectOption(tech);
  await self.locator('.tenant-switch').filter({hasText:'技术部'}).waitFor();
  await button(self,'企业管理').click();
  await button(self,'我的交接清单').click();
  await panel(self).getByText('薪资复核',{exact:true}).waitFor();
  await pending.route.fulfill({response:pending.response});
  await self.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
  assert(!(await panel(self).innerText()).includes('差旅报销'));
  assert.deepEqual(await panel(self).locator('dd').allTextContents(),['1','1','0','0']);
  const english=await open('owner',true);
  await review(english,true);
  await shot(english,'-en');
  assert.deepEqual(errors,[]);
  console.log('PASS Chromium',browser.version(),'delayed response cancelled on switch, English and Chinese');
 }finally{await browser.close()}
}
run().catch(e=>{console.error(e.stack.split('\n').filter(line=>!line.includes('fill(')).slice(0,12).join('\n'));process.exitCode=1});
