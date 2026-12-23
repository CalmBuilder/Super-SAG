// Re-login after an operator has replaced the previous owner and folder managers.
const {chromium}=require('playwright-core');
const assert=require('node:assert/strict');
const {origin,password,tenant}=JSON.parse(require('node:fs').readFileSync(0,'utf8'));
const button=(page,name)=>page.getByRole('button',{name,exact:true});

async function run(){
 const browser=await chromium.launch({headless:true,
  ...(process.env.CHROMIUM_PATH?{executablePath:process.env.CHROMIUM_PATH}:{}),
  args:['--no-sandbox','--no-proxy-server']});
 try{
  async function login(name){
   const page=await browser.newPage({locale:'zh-CN',viewport:{width:1366,height:768}});
   page.setDefaultTimeout(15000);
   await page.goto(origin);
   await page.locator('#enterprise-user').fill(name);
   await page.locator('#enterprise-password').fill(password);
   await page.locator('.login-card button.primary').click();
   await page.locator('#enterprise-tenant').selectOption(tenant);
   await button(page,'企业管理').click();
   return page.locator('main.management');
  }
  const original=await login('owner');
  await button(original,'我的交接清单').click();
  const checklist=original.locator('section.handover');
  await checklist.locator('dl').waitFor();
  assert.equal(await checklist.locator('.summary span').innerText(),'成员');
  assert.equal(await button(original,'成员管理').count(),0);
  assert.deepEqual(await checklist.locator('li span:first-child').allTextContents(),['部门资料']);
  await button(original,'目录授权').click();
  await original.getByText('部门资料',{exact:true}).waitFor();
  // HiddenRegister has a department-wide read grant. Only its manager can edit it.
  async function checkFolder(panel, name, level) {
   const row=panel.locator('.folder-row').filter({has:panel.page().getByText(name,{exact:true})});
   await row.waitFor();
   assert((await row.locator('.folder-name p').innerText()).includes('我的权限 · '+level+' ·'));
   assert.equal(await button(row,'目录授权').count(),level==='管理'?1:0);
  }
  assert(!(await original.innerText()).includes('PrivateLedger'));
  await checkFolder(original,'部门资料','管理');
  await checkFolder(original,'HiddenRegister','只读');
  const successor=await login('applicant');
  await button(successor,'成员管理').click();
  await successor.getByText('applicant · 所有者',{exact:true}).waitFor();
  await successor.getByText('owner · 成员',{exact:true}).waitFor();
  await button(successor,'目录授权').click();
  await successor.getByText('PrivateLedger',{exact:true}).waitFor();
  await checkFolder(successor,'PrivateLedger','管理');
  await checkFolder(successor,'HiddenRegister','只读');
  console.log('PASS Chromium',browser.version(),'fresh login, old owner is a member, only assigned folders are manageable');
 }finally{await browser.close()}
}
run().catch(error=>{console.error(error.message.split('\n')[0]);process.exitCode=1});
