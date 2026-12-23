// Exercise the original folder index dialog through the real enterprise workbench.
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const {spawn,execFileSync}=require('node:child_process');
const {createHash,randomUUID}=require('node:crypto');
const {createServer}=require('node:http');
const {once}=require('node:events');
const {chromium}=require('playwright-core');

const binary=path.resolve(process.argv[2]||'cli/target/debug/sag');
const stage=fs.mkdtempSync('/tmp/sag-folder-index-browser-');
const data=path.join(stage,'data'),password=randomUUID();
const cli=(args,input)=>execFileSync(binary,['enterprise','--data-dir',data,...args],{input,encoding:'utf8',
  stdio:['pipe','pipe','pipe'],timeout:30000}).trim();
async function wait(fn,timeout=30000){const end=Date.now()+timeout;let last;while(Date.now()<end){
 try{last=await fn();if(last)return last}catch(error){last=error.message}await new Promise(r=>setTimeout(r,150))}throw Error('Timeout: '+String(last))}
async function port(){const server=createServer();server.listen(0,'127.0.0.1');await once(server,'listening');
 const n=server.address().port;await new Promise(resolve=>server.close(resolve));return n}

async function main(){
 const tenant=cli(['init','--login','owner','--tenant','测试租户','--password-stdin'],password+'\n').split(' ').at(-1);
 cli(['add-user','--login','reader','--password-stdin'],password+'\n');
 const url='http://127.0.0.1:'+await port(),fd=fs.openSync(path.join(stage,'server.log'),'w',0o600);
 const app=spawn(binary,['enterprise','--data-dir',data,'serve','--port',new URL(url).port],{stdio:['ignore',fd,fd]});fs.closeSync(fd);
 let browser;
 try{
  await wait(()=>fetch(url).then(response=>response.ok));
  async function login(name){
   const response=await fetch(url+'/enterprise/login',{method:'POST',headers:{Origin:url,'Content-Type':'application/json'},
     body:JSON.stringify({login:name,password})});assert.equal(response.status,200);
   return {state:await response.json(),cookie:response.headers.get('set-cookie').split(';')[0]};
  }
  async function request(session,route,body,scoped=true){const headers={Cookie:session.cookie,Origin:url};
   if(scoped){headers['X-Sag-Tenant']=session.state.tenant_id;headers['X-Sag-Scope']=String(session.state.scope_version)}
   if(body!==undefined)headers['Content-Type']='application/json';
   const response=await fetch(url+'/enterprise/'+route,{method:body===undefined?'GET':'POST',headers,
     ...(body===undefined?{}:{body:JSON.stringify(body)})});const value=await response.json();
   assert.equal(response.status,200,JSON.stringify(value));return value;
  }
  const owner=await login('owner');
  owner.state=await request(owner,'switch',{tenant_id:tenant,scope_version:owner.state.scope_version},false);
  const folder=(await request(owner,'folder/create',{name:'验收目录',parent_id:null,operation_id:randomUUID()})).folder_id;
  const readerId=(await request(owner,'invite',{login:'reader'})).member_id;
  const reader=await login('reader');reader.state=await request(reader,'accept',{member_id:readerId},false);
  reader.state=await request(reader,'switch',{tenant_id:tenant,scope_version:reader.state.scope_version},false);
  const {acl_version}=await request(owner,'folder/permissions?folder_id='+folder);
  await request(owner,'folder/permissions',{folder_id:folder,custom:true,acl_version,grants:[
    {member_id:owner.state.member_id,level:3},{member_id:readerId,level:1}]});
  const target={folder_id:folder,name:'测试文件.md',operation_id:randomUUID()};
  const upload=await fetch(url+'/enterprise/upload?'+new URLSearchParams({target:JSON.stringify(target)}),{method:'POST',
    headers:{Cookie:owner.cookie,Origin:url,'X-Sag-Tenant':tenant,'X-Sag-Scope':String(owner.state.scope_version)},body:'# 示例\n\n测试内容。\n'});
  assert.equal(upload.status,200);const file=await upload.json();
  await wait(async()=>{const workspace=await request(owner,'workspace');
    return workspace.files.some(item=>item.id===file.id&&item.indexed)&&
      workspace.roots.every(item=>!['pending','indexing'].includes(item.status))},90000);
  browser=await chromium.launch({...(process.env.CHROMIUM_PATH ? {executablePath:process.env.CHROMIUM_PATH} : {}),args:['--no-sandbox','--no-proxy-server']});
  async function pageFor(session){const context=await browser.newContext({locale:'zh-CN',viewport:{width:1280,height:900},reducedMotion:'reduce'});
   const [name,value]=session.cookie.split('=');await context.addCookies([{name,value,url}]);
   const page=await context.newPage();page.setDefaultTimeout(12000);await page.goto(url);return page}
  const page=await pageFor(owner);
  const menu=()=>page.locator('#workspace-sidebar').getByRole('button',{name:'验收目录 的文件夹选项',exact:true});
  async function openOptions(){await menu().click();await page.getByRole('menuitem',{name:'索引设置',exact:true}).click();
   const dialog=page.getByRole('dialog',{name:'索引设置'});await dialog.getByRole('checkbox',{name:'索引 Markdown'}).waitFor();return dialog}
  let dialog=await openOptions();const markdown=()=>dialog.getByRole('checkbox',{name:'索引 Markdown'});
  assert.equal(await markdown().getAttribute('data-state'),'checked');
  if(process.env.SAG_TEST_REPORT_DIR)await dialog.screenshot({path:path.join(process.env.SAG_TEST_REPORT_DIR,'folder-index-dialog.png')});
  await markdown().click();await dialog.getByRole('button',{name:'保存',exact:true}).click();await dialog.waitFor({state:'hidden'});
  await wait(async()=>{const workspace=await request(owner,'workspace');return workspace.roots.every(item=>!['pending','indexing'].includes(item.status))},90000);
  dialog=await openOptions();assert.equal(await markdown().getAttribute('data-state'),'unchecked');
  await markdown().click();await dialog.getByRole('button',{name:'重新索引',exact:true}).click();await dialog.waitFor({state:'hidden'});
  await wait(async()=>{const workspace=await request(owner,'workspace');return workspace.files.some(item=>item.id===file.id&&item.indexed)},90000);
  dialog=await openOptions();assert.equal(await markdown().getAttribute('data-state'),'checked');
  await dialog.getByRole('button',{name:'取消',exact:true}).click();
  const readerPage=await pageFor(reader);
  await readerPage.locator('#workspace-sidebar').getByRole('button',{name:'验收目录 的文件夹选项',exact:true}).click();
  assert.equal(await readerPage.getByRole('menuitem',{name:'索引设置',exact:true}).count(),0);
  if(process.env.SAG_TEST_REPORT_DIR)fs.writeFileSync(path.join(process.env.SAG_TEST_REPORT_DIR,'browser-results.json'),JSON.stringify({
    candidate_sha256:createHash('sha256').update(fs.readFileSync(binary)).digest('hex'),source:'synthetic',
    checks:['原工作台打开索引设置','保存后回读','重新索引','只读用户不显示入口']},null,2)+'\n');
  console.log('PASS: 原目录设置弹窗、保存回读、重新索引及只读成员入口。');
 }finally{if(browser)await browser.close();if(app.exitCode===null){app.kill('SIGTERM');await once(app,'close')}
  fs.rmSync(stage,{recursive:true,force:true})}
}
main().catch(error=>{console.error(error.stack);process.exitCode=1});
