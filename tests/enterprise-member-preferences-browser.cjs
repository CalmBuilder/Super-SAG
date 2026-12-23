// Real workbench regression with disposable accounts and no external model calls.
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const {spawn,execFileSync}=require('node:child_process');
const {createHash,randomUUID}=require('node:crypto');
const {createServer}=require('node:net');
const {once}=require('node:events');
const {chromium}=require('playwright-core');
const binary=path.resolve(process.argv[2]||'cli/target/debug/sag');
const stage=fs.mkdtempSync('/tmp/sag-member-preferences-browser-');
const data=path.join(stage,'data'),password=randomUUID(),fakeKey='synthetic-key-'+randomUUID();
const env={...process.env,XDG_CONFIG_HOME:path.join(stage,'config'),APPDATA:path.join(stage,'config')};
const cli=(args,input)=>execFileSync(binary,['enterprise','--data-dir',data,...args],{input,encoding:'utf8',
  stdio:['pipe','pipe','pipe'],timeout:30000,env}).trim();
async function port(){const server=createServer();server.listen(0,'127.0.0.1');await once(server,'listening');
 const n=server.address().port;await new Promise(resolve=>server.close(resolve));return n}
async function wait(fn,timeout=30000){const end=Date.now()+timeout;let last;while(Date.now()<end){
 try{last=await fn();if(last)return last}catch(error){last=error.message}await new Promise(resolve=>setTimeout(resolve,150))}throw Error('Timeout: '+String(last))}

async function main(){
 const tenant=cli(['init','--login','owner','--tenant','样本租户','--password-stdin'],password+'\n').split(' ').at(-1);
 const otherTenant=randomUUID();
 cli(['add-tenant','--tenant-id',otherTenant,'--tenant','另一个租户','--owner','owner']);
 for(const name of ['first','second'])cli(['add-user','--login',name,'--password-stdin'],password+'\n');
 cli(['configure-model','--tenant-id',tenant,'--kind','answer','--url','https://api.302ai.cn/v1',
      '--model','qwen3.8-flash','--key-stdin'],fakeKey+'\n');
 const url='http://127.0.0.1:'+await port(),fd=fs.openSync(path.join(stage,'server.log'),'w',0o600);
 const app=spawn(binary,['enterprise','--data-dir',data,'serve','--port',new URL(url).port],{stdio:['ignore',fd,fd],env});fs.closeSync(fd);
 let browser;
 try{
  await wait(()=>fetch(url).then(response=>response.ok));
  async function login(name){
   const response=await fetch(url+'/enterprise/login',{method:'POST',headers:{Origin:url,'Content-Type':'application/json'},
    body:JSON.stringify({login:name,password})});assert.equal(response.status,200);
   return {state:await response.json(),cookie:response.headers.get('set-cookie').split(';')[0]};
  }
  async function request(session,route,body,scoped=true,expected=200){const headers={Cookie:session.cookie,Origin:url};
   if(scoped){headers['X-Sag-Tenant']=session.state.tenant_id;headers['X-Sag-Scope']=String(session.state.scope_version)}
   if(body!==undefined)headers['Content-Type']='application/json';
   const response=await fetch(url+'/enterprise/'+route,{method:body===undefined?'GET':'POST',headers,
    ...(body===undefined?{}:{body:JSON.stringify(body)})});const value=await response.json();
   assert.equal(response.status,expected,JSON.stringify(value));return value;
  }
  const owner=await login('owner');owner.state=await request(owner,'switch',{tenant_id:tenant,scope_version:owner.state.scope_version},false);
  const folder=(await request(owner,'folder/create',{name:'合成资料',parent_id:null,operation_id:randomUUID()})).folder_id;
  const people=[];
  for(const name of ['first','second']){
   const id=(await request(owner,'invite',{login:name})).member_id;
   const user=await login(name);user.state=await request(user,'accept',{member_id:id},false);
   user.state=await request(user,'switch',{tenant_id:tenant,scope_version:user.state.scope_version},false);
   people.push({id,...user});
  }
  const otherOwner=await login('owner');
  otherOwner.state=await request(otherOwner,'switch',{tenant_id:otherTenant,scope_version:otherOwner.state.scope_version},false);
  const otherOwnerBefore=await request(otherOwner,'workspace');
  const otherMember=(await request(otherOwner,'invite',{login:'first'})).member_id;
  const firstInOther=await login('first');
  firstInOther.state=await request(firstInOther,'accept',{member_id:otherMember},false);
  firstInOther.state=await request(firstInOther,'switch',{tenant_id:otherTenant,scope_version:firstInOther.state.scope_version},false);
  const {acl_version}=await request(owner,'folder/permissions?folder_id='+folder);
  await request(owner,'folder/permissions',{folder_id:folder,custom:true,acl_version,grants:[
   {member_id:owner.state.member_id,level:3},...people.map(p=>({member_id:p.id,level:2}))]});
  const workspace=await request(people[0],'workspace');
  assert.equal(workspace.configurable,false);assert.equal(workspace.settings.answer.url,'');
  assert.equal(workspace.settings.answer.has_key,true);
  assert.deepEqual(workspace.reasoning_levels['qwen3.8-flash'],['none','low','medium','high','max']);
  assert(!JSON.stringify(workspace).includes(fakeKey));assert(!JSON.stringify(workspace).includes('api.302ai.cn'));
  const ownerWorkspace=await request(owner,'workspace');
  await request(people[0],'settings/save',{revision:ownerWorkspace.settings.tenant_config_revision,
    sections:['answer'],settings:ownerWorkspace.settings},true,403);
  browser=await chromium.launch({...(process.env.CHROMIUM_PATH ? {executablePath:process.env.CHROMIUM_PATH} : {}),args:['--no-sandbox','--no-proxy-server']});
  async function pageFor(session){const context=await browser.newContext({locale:'zh-CN',viewport:{width:1280,height:900},reducedMotion:'reduce'});
   const [name,value]=session.cookie.split('=');await context.addCookies([{name,value,url}]);
   const page=await context.newPage();page.setDefaultTimeout(12000);await page.goto(url);return page}
  const first=await pageFor(people[0]);
  const openSettings=async page=>{await page.getByRole('button',{name:'设置',exact:true}).click();const dialog=page.getByRole('dialog',{name:'设置'});
   await dialog.getByRole('button',{name:'问答设置',exact:true}).click();return dialog};
  let dialog=await openSettings(first);
  const source=dialog.getByRole('switch',{name:'显示回答底部来源卡片'});
  assert.equal(await source.getAttribute('aria-checked'),'true');await source.click();
  const ask=dialog.getByRole('switch',{name:'每次询问保存位置'});
  assert.equal(await ask.getAttribute('aria-checked'),'false');await ask.click();
  await dialog.getByLabel('默认保存文件夹').fill('/合成资料');
  assert.equal(await dialog.getByLabel('系统提示词').count(),0);
  await dialog.getByRole('button',{name:'思考强度',exact:true}).click();
  let slider=first.getByRole('slider',{name:'模型思考强度'});await slider.waitFor();
  await slider.focus();await slider.press('End');await slider.press('ArrowLeft');
  assert.equal(await slider.getAttribute('aria-valuetext'),'高');
  await dialog.getByRole('button',{name:'保存设置',exact:true}).click();await dialog.waitFor({state:'hidden'});
  await wait(async()=>{const current=await request(people[0],'workspace');return current.preferences?.show_answer_sources===false &&
    current.preferences?.notes?.folder==='/合成资料' && current.preferences?.notes?.ask_location===true &&
    current.preferences?.model_profiles?.['qwen3.8-flash']?.reasoning_effort==='high'});
  await first.reload();dialog=await openSettings(first);
  assert.equal(await dialog.getByRole('switch',{name:'显示回答底部来源卡片'}).getAttribute('aria-checked'),'false');
  assert.equal(await dialog.getByRole('switch',{name:'每次询问保存位置'}).getAttribute('aria-checked'),'true');
  assert.equal(await dialog.getByLabel('默认保存文件夹').inputValue(),'/合成资料');
  await dialog.getByRole('button',{name:'思考强度',exact:true}).click();
  slider=first.getByRole('slider',{name:'模型思考强度'});await slider.waitFor();assert.equal(await slider.getAttribute('aria-valuetext'),'高');
  await dialog.getByRole('button',{name:'取消',exact:true}).click();await dialog.waitFor({state:'hidden'});
  const ownerAfter=await request(owner,'workspace'),second=await request(people[1],'workspace');
  const firstOtherWorkspace=await request(firstInOther,'workspace');
  assert.notEqual(ownerAfter.preferences?.show_answer_sources,false);
  assert.notEqual(second.preferences?.show_answer_sources,false);
  assert(!second.preferences?.notes?.folder);assert(!second.preferences?.model_profiles?.['qwen3.8-flash']?.reasoning_effort);
  assert.notEqual(firstOtherWorkspace.preferences?.show_answer_sources,false);
  assert(!firstOtherWorkspace.preferences?.notes?.folder);
  assert.equal(ownerAfter.settings.tenant_config_revision,ownerWorkspace.settings.tenant_config_revision);
  const other=await pageFor(people[1]);const otherDialog=await openSettings(other);
  assert.equal(await otherDialog.getByRole('switch',{name:'显示回答底部来源卡片'}).getAttribute('aria-checked'),'true');
  await otherDialog.getByRole('button',{name:'取消',exact:true}).click();
  const ownerPage=await pageFor(owner);const ownerDialog=await openSettings(ownerPage);
  const ownerSource=ownerDialog.getByRole('switch',{name:'显示回答底部来源卡片'});
  assert.equal(await ownerSource.getAttribute('aria-checked'),'true');await ownerSource.click();
  await ownerDialog.getByRole('button',{name:'保存设置',exact:true}).click();await ownerDialog.waitFor({state:'hidden'});
  await wait(async()=>{const saved=await request(owner,'workspace');return saved.preferences?.show_answer_sources===false});
  const ownerSaved=await request(owner,'workspace'),secondStill=await request(people[1],'workspace');
  assert.equal(ownerSaved.settings.tenant_config_revision,ownerWorkspace.settings.tenant_config_revision);
  assert.notEqual(secondStill.preferences?.show_answer_sources,false);
  await first.locator('.workspace-switch').getByRole('button',{name:'问答',exact:true}).click();
  const opener=first.getByRole('button',{name:'模型与思考强度'});await opener.click();
  slider=first.getByRole('slider',{name:'模型思考强度'});await slider.waitFor();assert.equal(await slider.getAttribute('aria-valuetext'),'高');
  async function setRuntime(section,label,key){
   await ownerPage.getByRole('button',{name:'设置',exact:true}).click();
   const settings=ownerPage.getByRole('dialog',{name:'设置'});
   await settings.getByRole('button',{name:section,exact:true}).click();
   const input=settings.getByLabel(label,{exact:true});await input.waitFor({state:'attached'});
   await settings.locator('details.runtime-settings > summary').click();
   const old=Number(await input.inputValue()),next=old===2?3:2;await input.fill(String(next));
   await settings.getByRole('button',{name:'保存设置',exact:true}).click();await settings.waitFor({state:'hidden'});
   await wait(async()=>{const updated=await request(owner,'workspace');return updated.settings.runtime[key]===next});
  }
  await setRuntime('模型设置','模型失败重试次数','retry_count');
  await setRuntime('问答设置','文档折叠并发数','fold_concurrency');
  await setRuntime('搜索设置','本地查询工作线程数','query_workers');
  const otherAfterRuntime=await request(otherOwner,'workspace');
  assert.equal(otherAfterRuntime.settings.tenant_config_revision,otherOwnerBefore.settings.tenant_config_revision);
  await ownerPage.getByRole('button',{name:'设置',exact:true}).click();
  const remoteSettings=ownerPage.getByRole('dialog',{name:'设置'});
  await remoteSettings.getByRole('button',{name:'远程服务',exact:true}).click();
  await remoteSettings.getByRole('button',{name:'创建 Key',exact:true}).click();
  const createKey=ownerPage.getByRole('dialog',{name:'创建 Key'});
  await createKey.getByLabel('Key 名称').fill('合成验收 Key');
  await createKey.getByLabel('选择 合成资料').check();
  await createKey.getByRole('button',{name:'创建 Key',exact:true}).click();
  const apiKey=await createKey.locator('.api-secret').innerText();assert(apiKey.length>20);
  let apiResponse=await fetch(url+'/v1/folders',{headers:{Authorization:'Bearer '+apiKey}});
  assert.equal(apiResponse.status,200);
  const apiFolders=await apiResponse.json();
  assert(apiFolders.folders.some(item=>item.path.endsWith('/合成资料')));
  await createKey.getByRole('button',{name:'完成',exact:true}).click();
  await remoteSettings.getByRole('button',{name:'撤销 合成验收 Key',exact:true}).click();
  const revoke=ownerPage.getByRole('dialog',{name:'撤销 Key'});
  await revoke.getByRole('button',{name:'确认撤销',exact:true}).click();await revoke.waitFor({state:'hidden'});
  apiResponse=await fetch(url+'/v1/folders',{headers:{Authorization:'Bearer '+apiKey}});
  assert.equal(apiResponse.status,401);
  if(process.env.SAG_TEST_REPORT_DIR){
   fs.mkdirSync(process.env.SAG_TEST_REPORT_DIR,{recursive:true});
   fs.writeFileSync(path.join(process.env.SAG_TEST_REPORT_DIR,'member-preferences.json'),JSON.stringify({
    candidate_sha256:createHash('sha256').update(fs.readFileSync(binary)).digest('hex'),
    source:'synthetic',real_model_calls:0,checks:['普通成员的原设置入口和问答区思考强度','成员间及跨租户偏好隔离与刷新回读','租户管理员个人偏好不改变租户配置','管理员模型、问答、搜索运行参数保存并跨租户隔离',
     '笔记目录和询问偏好','成员不得修改租户配置','隐藏模型地址及密钥','远程服务页面创建限定目录的 API Key 并撤销'],cleanup:'temporary instance removed'},null,2)+'\n');
  }
  console.log('PASS: 普通成员个人偏好可设置、隔离、回读，且租户配置和模型连接保持受保护。');
 }finally{if(browser)await browser.close();if(app.exitCode===null){app.kill('SIGTERM');await once(app,'close')}
  fs.rmSync(stage,{recursive:true,force:true})}
}
main().catch(error=>{console.error(error.stack);process.exitCode=1});
