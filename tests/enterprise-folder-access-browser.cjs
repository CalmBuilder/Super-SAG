// Run through enterprise-organizations-e2e.py --access --browser with synthetic data.
const {chromium}=require('playwright-core');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const {origin,password,finance}=JSON.parse(fs.readFileSync(0,'utf8'));
const button=(scope,name)=>scope.getByRole('button',{name,exact:true});
const row=(page,name)=>page.locator('.folder-row').filter({hasText:name});
const details=page=>page.locator('.access-details');
const errors=[];
async function run(){
 const browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox','--no-proxy-server']});
 try{
  async function open(login,en=false){
   const page=await browser.newPage({locale:en?'en-US':'zh-CN',viewport:{width:1280,height:800},reducedMotion:'reduce'});
   page.setDefaultTimeout(9000);
   page.on('pageerror',e=>errors.push(e.message));
   await page.goto(origin);
   await page.locator('#enterprise-user').fill(login);
   await page.locator('#enterprise-password').fill(password);
   await page.locator('.login-card button.primary').click();
   await page.locator('#enterprise-tenant').selectOption(finance);
   await page.getByRole('button',{name:/^(企业管理|Enterprise management)$/}).waitFor();
   if(en&&await button(page,'设置').count()){
    await button(page,'设置').click();
    await button(page,'界面语言').click();
    await page.getByRole('option',{name:'English',exact:true}).click();
    await button(page,'Save settings').click();
    await page.getByRole('dialog').waitFor({state:'hidden'});
   }
   await button(page,en?'Enterprise management':'企业管理').click();
   await button(page.locator('nav.settings-nav'),en?'Folder access':'目录授权').click();
   await row(page,'报销指南').first().waitFor();
   return page;
  }
  const user=await open('employee');
  const folders=user.locator('.settings-content');
  for(const hidden of ['未公开预算','独立复核','applicant'])assert(!(await folders.innerText()).includes(hidden));
  assert.equal(await button(folders,'目录授权').count(),0);
  await button(row(user,'报销指南'),'权限来源').click();
  await details(user).getByText('生效权限 · 编辑').waitFor();
  assert.deepEqual(await details(user).locator('dd').allTextContents(),['差旅报销','编辑','只读']);
  assert.equal(await details(user).locator('select').count(),0);
  await user.setViewportSize({width:390,height:844});
  assert(await user.locator('.management,.settings-content,.folder-row,.access-details').evaluateAll(
   els=>els.every(el=>el.scrollWidth<=el.clientWidth+1)));

  const admin=await open('applicant');
  await button(row(admin,'报销指南'),'权限来源').click();
  await details(admin).getByText('生效权限 · 只读').waitFor();
  assert.equal(await details(admin).locator('select').count(),0);
  await admin.close();
  for(const en of [false,true]){
   const manager=await open('owner',en);
   const trigger=button(row(manager,'报销指南').first(),en?'Access details':'权限来源');
   await trigger.click();
   const panel=details(manager);
   await panel.getByText(en?'Effective access · Manage':'生效权限 · 管理').waitFor();
   const select=panel.locator('select');
   assert.deepEqual(await select.locator('option').allTextContents(),[en?'My access':'我的权限','applicant','employee']);
   await select.selectOption({label:'employee'});
   await panel.getByText(en?'Effective access · Edit':'生效权限 · 编辑').waitFor();
   assert.equal(await panel.locator('dd').first().innerText(),'差旅报销');
   if(process.env.SAG_ACCESS_SCREENSHOTS){
    await manager.locator('#notice').waitFor({state:'hidden',timeout:12000});
    await manager.mouse.move(5,5);
    await manager.evaluate(()=>document.fonts.ready);
    await manager.screenshot({path:path.join(process.env.SAG_ACCESS_SCREENSHOTS,'product-enterprise-access'+(en?'-en':'')+'.png')});
   }
   await button(row(manager,'独立复核'),en?'Access details':'权限来源').click();
   await panel.locator('select').selectOption({label:'employee'});
   await panel.getByText(en?'No access to this folder.':'无权访问此目录。').waitFor();
   assert.equal(await manager.getByRole('dialog').count(),0);
   if(en){
    // Revoke both the department and direct grants while the employee still has the explanation open.
    const status=await manager.evaluate(async()=>{
     const session=await (await fetch('/enterprise/session')).json();
     const headers={'X-Sag-Tenant':session.tenant_id,'X-Sag-Scope':String(session.scope_version),'Content-Type':'application/json'};
     const rows=await (await fetch('/enterprise/folders',{headers})).json();
     const folder_id=rows.find(row=>row.name==='差旅报销').id;
     const path='/enterprise/folder/permissions';
     const {acl_version}=await (await fetch(path+'?folder_id='+folder_id,{headers})).json();
     return (await fetch(path,{method:'POST',headers,body:JSON.stringify({
      folder_id,custom:true,acl_version,grants:[{member_id:session.member_id,level:3}],
     })})).status;
    });
    assert.equal(status,200);
    await details(user).waitFor({state:'detached'});
    assert(!(await user.locator('body').innerText()).includes('报销指南'));
    await user.close();
    console.log('PASS open explanation cleared after revocation');
   }
   await manager.close();
  }
  assert.deepEqual(errors,[]);
  console.log('PASS Chromium',browser.version(),'self, manager, department admin, inheritance, scope, Chinese, English, 390px');
 }finally{await browser.close()}
}
run().catch(error=>{console.error(error);process.exitCode=1});
