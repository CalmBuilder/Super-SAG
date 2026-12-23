// Check that folder managers can select formats without managing server components.
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const {spawn,execFileSync}=require('node:child_process');
const {createHash,randomUUID}=require('node:crypto');
const {createServer}=require('node:http');
const {once}=require('node:events');
const {chromium}=require('playwright-core');

const binary=path.resolve(process.argv[2]||'cli/target/debug/sag');
const stage=fs.mkdtempSync('/tmp/sag-docling-browser-');
const data=path.join(stage,'data'),password=randomUUID();
const cli=(args,input)=>execFileSync(binary,['enterprise','--data-dir',data,...args],{input,encoding:'utf8',
 stdio:['pipe','pipe','pipe'],timeout:30000}).trim();
async function wait(fn,timeout=30000){const end=Date.now()+timeout;let last;while(Date.now()<end){
 try{last=await fn();if(last)return last}catch(error){last=error.message}await new Promise(r=>setTimeout(r,150))}throw Error('Timeout: '+String(last))}
async function port(){const socket=createServer();socket.listen(0,'127.0.0.1');await once(socket,'listening');
 const n=socket.address().port;await new Promise(resolve=>socket.close(resolve));return n}

async function main(){
 const tenant=cli(['init','--login','owner','--tenant','测试租户','--password-stdin'],password+'\n').split(' ').at(-1);
 cli(['add-user','--login','manager','--password-stdin'],password+'\n');
 const url='http://127.0.0.1:'+await port(),fd=fs.openSync(path.join(stage,'server.log'),'w',0o600);
 const app=spawn(binary,['enterprise','--data-dir',data,'serve','--port',new URL(url).port],{stdio:['ignore',fd,fd]});fs.closeSync(fd);
 let browser;
 try{
  await wait(()=>fetch(url).then(response=>response.ok));
  async function login(name){const response=await fetch(url+'/enterprise/login',{method:'POST',headers:{Origin:url,'Content-Type':'application/json'},
   body:JSON.stringify({login:name,password})});assert.equal(response.status,200);
   return {state:await response.json(),cookie:response.headers.get('set-cookie').split(';')[0]}}
  async function request(session,route,body,scoped=true){const headers={Cookie:session.cookie,Origin:url};
   if(scoped){headers['X-Sag-Tenant']=session.state.tenant_id;headers['X-Sag-Scope']=String(session.state.scope_version)}
   if(body!==undefined)headers['Content-Type']='application/json';const response=await fetch(url+'/enterprise/'+route,
    {method:body===undefined?'GET':'POST',headers,...(body===undefined?{}:{body:JSON.stringify(body)})});
   const value=await response.json();assert.equal(response.status,200,JSON.stringify(value));return value}
  const owner=await login('owner');owner.state=await request(owner,'switch',{tenant_id:tenant,scope_version:owner.state.scope_version},false);
  const folder=(await request(owner,'folder/create',{name:'验收资料',parent_id:null,operation_id:randomUUID()})).folder_id;
  const managerId=(await request(owner,'invite',{login:'manager'})).member_id;
  const manager=await login('manager');manager.state=await request(manager,'accept',{member_id:managerId},false);
  manager.state=await request(manager,'switch',{tenant_id:tenant,scope_version:manager.state.scope_version},false);
  const {acl_version}=await request(owner,'folder/permissions?folder_id='+folder);
  await request(owner,'folder/permissions',{folder_id:folder,custom:true,acl_version,grants:[
    {member_id:owner.state.member_id,level:3},{member_id:managerId,level:3}]});
  browser=await chromium.launch({...(process.env.CHROMIUM_PATH ? {executablePath:process.env.CHROMIUM_PATH} : {}),args:['--no-sandbox','--no-proxy-server']});
  const context=await browser.newContext({locale:'zh-CN',viewport:{width:1280,height:900},reducedMotion:'reduce'});
  const [name,value]=manager.cookie.split('=');await context.addCookies([{name,value,url}]);
  const page=await context.newPage();page.setDefaultTimeout(12000);await page.goto(url);
  await page.locator('#workspace-sidebar').getByRole('button',{name:'验收资料 的文件夹选项',exact:true}).click();
  await page.getByRole('menuitem',{name:'索引设置',exact:true}).click();
  const index=page.getByRole('dialog',{name:'索引设置'});
  await index.getByRole('button',{name:'选择更多文件格式'}).click();
  const formats=page.getByRole('dialog',{name:'全部支持格式'});
  await formats.getByText('组件由服务器部署者管理',{exact:true}).waitFor();
  assert.equal(await formats.getByRole('button',{name:'安装 Docling'}).count(),0);
  assert.equal(await formats.getByRole('button',{name:'卸载相关组件'}).count(),0);
  assert(await formats.getByLabel('转换并行数').isDisabled());
  await formats.getByRole('checkbox',{name:'转换 .png'}).click();
  await formats.getByRole('button',{name:'应用',exact:true}).click();
  await formats.getByRole('alert').filter({hasText:'所选格式需要服务器组件'}).waitFor();
  if(process.env.SAG_TEST_REPORT_DIR){await formats.screenshot({path:path.join(process.env.SAG_TEST_REPORT_DIR,'component-dialog.png')});
   fs.writeFileSync(path.join(process.env.SAG_TEST_REPORT_DIR,'browser-results.json'),JSON.stringify({
    candidate_sha256:createHash('sha256').update(fs.readFileSync(binary)).digest('hex'),source:'synthetic',
    checks:['目录管理员查看格式','组件由部署者管理','缺少组件提示','租户并行数权限']},null,2)+'\n')}
  console.log('PASS: 目录管理员可以查看格式，组件安装和租户并行数权限提示清楚。');
 }finally{if(browser)await browser.close();if(app.exitCode===null){app.kill('SIGTERM');await once(app,'close')}
  fs.rmSync(stage,{recursive:true,force:true})}
}
main().catch(error=>{console.error(error.stack);process.exitCode=1});
