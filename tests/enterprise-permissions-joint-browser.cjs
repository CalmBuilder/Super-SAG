// Run through enterprise-organizations-e2e.py --joint on its disposable instance.
const assert=require('node:assert/strict');
const fs=require('node:fs');
const {chromium}=require('playwright-core');
const {origin,password,finance,tech,folder,mid,version}=JSON.parse(fs.readFileSync(0,'utf8'));
const button=(scope,name)=>scope.getByRole('button',{name,exact:true});
const nav=page=>page.locator('nav.settings-nav');
const row=page=>page.locator('.folder-row').filter({hasText:'部门资料'});
const library=page=>page.getByRole('region',{name:/^(File list|Grid view)$/});
const empty='No accessible folders in this department.';
const errors=[];

async function login(browser,user,tenant=finance){
 const english=user==='employee';
 const page=await browser.newPage({locale:english?'en-US':'zh-CN',viewport:{width:1280,height:800}});
 page.setDefaultTimeout(12000);
 page.on('pageerror',e=>errors.push(e.message));
 await page.goto(origin);
 await page.locator('#enterprise-user').fill(user);
 await page.locator('#enterprise-password').fill(password);
 await page.locator('.login-card button.primary').click();
 await page.locator('#enterprise-tenant').selectOption(tenant);
 await page.getByRole('button',{name:/^(企业管理|Enterprise management)$/}).waitFor();
 if(english&&await button(page,'设置').count()){
  await button(page,'设置').click();
  await button(page,'界面语言').click();
  await page.getByRole('option',{name:'English',exact:true}).click();
  await button(page,'Save settings').click();
  await page.getByRole('dialog').waitFor({state:'hidden'});
 }
 await button(page,english?'Enterprise management':'企业管理').waitFor();
 return page;
}
async function showAccess(page){
 await button(page,'Enterprise management').click();
 await button(nav(page),'Folder access').click();
}
async function noAccess(page){
 await page.locator('.settings-group > p:not([role=status])').waitFor();
 assert.equal(await page.locator('.settings-content .settings-group').innerText(),empty);
 assert.equal(await row(page).count(),0);
}
const original=Buffer.from('Joint access check 7289');
async function save(page,path,label,expected){
 const sent=page.waitForResponse(r=>r.url().endsWith('/enterprise/'+path)&&r.request().method()==='POST');
 await label.click();
 const response=await sent;
 assert.equal(response.status(),200,path);
 const payload=response.request().postDataJSON();
 assert.equal(payload.acl_version,expected);
 return payload;
}
async function role(page,promote,expected){
 await button(nav(page),'成员管理').click();
 const member=page.locator('.member-row').filter({hasText:'employee'});
 const body=await save(page,'member',button(member,promote?'设为管理员':'设为成员'),expected);
 assert.equal(body.member_id,mid);
 assert.equal(body.action,promote?'admin':'member');
 await button(member,promote?'设为成员':'设为管理员').waitFor();
}
async function grants(page,stage,expected){
 await button(nav(page),'目录授权').click();
 await button(row(page),'目录授权').click();
 const person=page.getByLabel('授权对象',{exact:true});
 await person.waitFor();
 if(stage==='edit'){
  for(const [id,level] of [['','只读'],[mid,'编辑']]){
   await person.selectOption(id);
   await page.getByLabel('目录权限',{exact:true}).selectOption({label:level});
   await button(page,'添加授权').click();
  }
 }else{
  const remove=stage==='read'?'employee · 编辑':'租户全员 · 只读';
  await button(page.locator('.access-line').filter({hasText:remove}),'移除').click();
 }
 const body=await save(page,'folder/permissions',button(page,'保存'),expected);
 assert.equal(body.folder_id,folder);
 assert.deepEqual(body.grants.filter(g=>g.level!==3).map(g=>[g.member_id,g.level]),
  stage==='edit'?[[null,1],[mid,2]]:stage==='read'?[[null,1]]:[]);
 await button(row(page),'目录授权').waitFor();
}
async function explain(page,level){
 if(!await nav(page).isVisible())await showAccess(page);
 else await button(nav(page),'Folder access').click();
 await button(row(page),'Access details').click();
 const panel=page.locator('.access-details');
 await panel.getByText('Effective access · '+level,{exact:true}).waitFor();
 assert.deepEqual(await panel.locator('dd').allTextContents(),['部门资料',level==='Edit'?'Edit':'None','Read-only']);
 assert.equal(await panel.locator('select').count(),0);
 await button(page,'Go up one level').click();
}
async function browse(page){
 await button(page.locator('#workspace-sidebar'),'部门资料').click();
 await library(page).getByRole('heading',{name:'部门资料',exact:true}).waitFor();
}
async function writeControls(page){
 const labels=['Upload file','Upload folder','Create folder','New document'];
 const counts=await Promise.all(labels.map(label=>button(library(page),label).count()));
 return labels.filter((label,i)=>counts[i]);
}
async function upload(page){
 assert.deepEqual(await writeControls(page),['Upload file','Upload folder','Create folder','New document']);
 const [chooser]=await Promise.all([page.waitForEvent('filechooser'),button(library(page),'Upload file').click()]);
 const sent=page.waitForResponse(r=>new URL(r.url()).pathname==='/enterprise/upload');
 await chooser.setFiles({name:'joint.txt',mimeType:'text/plain',buffer:original});
 const response=await sent;
 assert.equal(response.status(),200);
 const file=await response.json();
 assert.equal(file.folder_id,folder);
 assert.equal(file.revision,1);
 await button(library(page),'joint.txt').waitFor();
 return file;
}
async function readOnly(page){
 await browse(page);
 const file=button(library(page),'joint.txt');
 await file.waitFor();
 const status=await page.evaluate(async folder=>{
  const session=await (await fetch('/enterprise/session')).json();
  const headers={'X-Sag-Tenant':session.tenant_id,'X-Sag-Scope':String(session.scope_version)};
  const body={folder_id:folder,name:'read-only.txt',operation_id:crypto.randomUUID()};
  const write=await fetch('/enterprise/upload?target='+encodeURIComponent(JSON.stringify(body)),{
   method:'POST',headers:{...headers,'Content-Type':'application/octet-stream'},body:'read-only'});
  const listing=await fetch('/enterprise/files?folder_id='+folder,{headers});
  return [write.status,listing.status,(await listing.json()).map(f=>f.name)];
 },folder);
 assert.deepEqual(status,[404,200,['joint.txt']]);
 const shown=await writeControls(page);
 console.log('Read-only HTTP',JSON.stringify(status),'write controls',JSON.stringify(shown));
 if(process.env.SAG_JOINT_SHOT)await library(page).screenshot({path:process.env.SAG_JOINT_SHOT});
 assert.deepEqual(shown,[]);
 await file.click();
 const [download]=await Promise.all([page.waitForEvent('download'),button(page,'Download original').click()]);
 assert.deepEqual(fs.readFileSync(await download.path()),original);
}
async function denied(page,file){
 const statuses=await page.evaluate(async({folder,file})=>{
  const session=await (await fetch('/enterprise/session')).json();
  const headers={'X-Sag-Tenant':session.tenant_id,'X-Sag-Scope':String(session.scope_version)};
  const ref='?file_id='+file.id+'&revision='+file.revision;
  const routes=['folder/access?folder_id='+folder,'files?folder_id='+folder,'file/preview'+ref,'file/download'+ref];
  return Promise.all(routes.map(async path=>(await fetch('/enterprise/'+path,{headers})).status));
 },{folder,file});
 assert.deepEqual(statuses,[404,404,404,404]);
}
async function signOut(page){
 if(await nav(page).isVisible())await button(page,'Go up one level').click();
 const ended=page.waitForResponse(r=>r.url().endsWith('/enterprise/logout'));
 await button(page.locator('#workspace-sidebar'),'Sign out').click();
 assert.equal((await ended).status(),200);
 await page.locator('#enterprise-user').waitFor();
 await page.close();
}
async function run(){
 const browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox','--no-proxy-server']});
 try{
  const owner=await login(browser,'owner');
  const staff=await login(browser,'employee');
  await showAccess(staff);
  await noAccess(staff);
  await button(owner,'企业管理').click();
  await role(owner,true,version);
  await button(nav(staff),'Manage members').waitFor();
  await button(nav(staff),'Folder access').click();
  await noAccess(staff);
  console.log('PASS English empty state, department promotion gives no folder access');
  await grants(owner,'edit',version+1);
  await explain(staff,'Edit');
  await browse(staff);
  const file=await upload(staff);
  await showAccess(staff);
  await role(owner,false,version+2);
  await button(nav(staff),'My handover checklist').waitFor();
  await explain(staff,'Edit');
  await signOut(staff);
  console.log('PASS editor upload and independent folder access after department demotion');
  const reader=await login(browser,'employee');
  await showAccess(reader);
  await explain(reader,'Edit');
  await grants(owner,'read',version+3);
  await reader.waitForResponse(async r=>r.url().endsWith('/enterprise/session')&&r.ok()&&(await r.json()).acl_version===version+4);
  await explain(reader,'Read-only');
  await readOnly(reader);
  console.log('PASS fresh login, fallback to department read-only, hidden upload and matching download');
  await grants(owner,'none',version+4);
  await button(reader,'Download original').waitFor({state:'detached'});
  assert(!(await reader.locator('body').innerText()).includes('joint.txt'));
  await denied(reader,file);
  await showAccess(reader);
  await noAccess(reader);
  await signOut(reader);
  for(const tenant of [finance,tech]){
   const fresh=await login(browser,'employee',tenant);
   await showAccess(fresh);
   await noAccess(fresh);
   await denied(fresh,file);
   await signOut(fresh);
  }
  console.log('PASS open document cleared, original, preview and access denied after revocation, fresh login and separate department');
  assert.deepEqual(errors,[]);
  console.log('PASS Chromium',browser.version(),'joint checks');
 }finally{await browser.close()}
}
run().catch(e=>{console.error(e);process.exitCode=1});
