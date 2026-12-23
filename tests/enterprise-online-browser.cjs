// Uses a real Chromium window, an isolated enterprise service and local fake API.
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const {spawn,execFileSync}=require('node:child_process');
const {randomUUID,createHash}=require('node:crypto');
const {createServer}=require('node:http');
const {once}=require('node:events');
const {chromium}=require('playwright-core');

const binary=path.resolve(process.argv[2]||'cli/target/debug/sag');
const stage=fs.mkdtempSync('/tmp/super-sag-online-browser-');
const data=path.join(stage,'data'),password=randomUUID();
const env={...process.env,XDG_CONFIG_HOME:path.join(stage,'config'),APPDATA:path.join(stage,'config')};
function cli(args,input){return execFileSync(binary,['enterprise','--data-dir',data,...args],{input,encoding:'utf8',stdio:['pipe','pipe','pipe'],timeout:30000,env}).trim()}
async function bind(server){server.listen(0,'127.0.0.1');await once(server,'listening');return server.address().port}
async function wait(fn,timeout=30000){const until=Date.now()+timeout;while(Date.now()<until){try{const result=await fn();if(result)return result}catch{}await new Promise(r=>setTimeout(r,150))}throw Error('Timed out')}

async function main(){
 const tenant=cli(['init','--login','owner','--tenant','测试租户','--system-admin','--password-stdin'],password+'\n').split(' ').at(-1);
 const fixture=createServer((_req,res)=>{const body=JSON.stringify({items:[{id:'1',title:'模拟数据源内容'}]});res.writeHead(200,{'Content-Type':'application/json'});res.end(body)});
 const fixturePort=await bind(fixture),socket=createServer(),port=await bind(socket);await new Promise(r=>socket.close(r));
 const url='http://127.0.0.1:'+port,fd=fs.openSync(path.join(stage,'server.log'),'w',0o600);
 const app=spawn(binary,['enterprise','--data-dir',data,'serve','--port',String(port)],{stdio:['ignore',fd,fd],env});fs.closeSync(fd);
 let browser;
 try{
  await wait(()=>fetch(url).then(r=>r.ok));
  const response=await fetch(url+'/enterprise/login',{method:'POST',headers:{Origin:url,'Content-Type':'application/json'},body:JSON.stringify({login:'owner',password})});
  assert.equal(response.status,200);let state=await response.json();const cookie=response.headers.get('set-cookie').split(';')[0];
  async function req(route,body,scoped=true){const headers={Cookie:cookie,Origin:url};if(scoped){headers['X-Sag-Tenant']=state.tenant_id;headers['X-Sag-Scope']=String(state.scope_version)}
   if(body!==undefined)headers['Content-Type']='application/json';const r=await fetch(url+'/enterprise/'+route,{method:body===undefined?'GET':'POST',headers,...(body===undefined?{}:{body:JSON.stringify(body)})});return {status:r.status,value:await r.json()}}
  let r=await req('switch',{tenant_id:tenant,scope_version:state.scope_version},false);assert.equal(r.status,200);state=r.value;
  async function folder(name,parent_id){const result=await req('folder/create',{name,parent_id,operation_id:randomUUID()});assert.equal(result.status,200);return result.value.folder_id}
  const parent=await folder('示例资料',null),nested=await folder('自动资料',parent);
  browser=await chromium.launch({...(process.env.CHROMIUM_PATH ? {executablePath:process.env.CHROMIUM_PATH} : {}),args:['--no-sandbox']});
  const context=await browser.newContext({locale:'zh-CN',viewport:{width:1280,height:900},reducedMotion:'reduce'});
  const [name,value]=cookie.split('=');await context.addCookies([{name,value,url}]);const page=await context.newPage();await page.goto(url);
  await page.getByRole('button',{name:'企业管理',exact:true}).click();
  const management=page.getByRole('main',{name:'企业管理'});
  await management.getByRole('button',{name:'数据源网络',exact:true}).click();
  const network=management.getByRole('switch',{name:'允许租户数据源访问内网 API'});
  await wait(async()=>!(await network.isDisabled()));assert.equal(await network.getAttribute('aria-checked'),'false');
  await network.click();await wait(async()=>(await network.getAttribute('aria-checked'))==='true');
  await management.getByRole('button',{name:'返回上一层'}).click();
  await page.getByRole('button',{name:'设置',exact:true}).click();const settings=page.getByRole('dialog',{name:'设置'});
  await settings.getByRole('button',{name:'数据源',exact:true}).click();
  for(const name of ['飞书','Lark']){
   const row=settings.locator('.data-import-row').filter({hasText:name});
   await row.waitFor({state:'visible'});
   assert.equal(await row.count(),1);assert.match(await row.innerText(),/暂未开放/);
   assert.equal(await row.locator('button').count(),0);
  }
  await settings.getByRole('button',{name:'配置 API 请求',exact:true}).click();
  const dialog=page.getByRole('dialog',{name:'配置 API 请求'});
  await dialog.getByLabel('连接名称').fill('浏览器验收');await dialog.getByLabel('API 地址').fill(`http://127.0.0.1:${fixturePort}/records`);
  await dialog.getByLabel('允许内网 API').check();await dialog.getByRole('button',{name:'测试请求'}).click();
  await dialog.getByLabel('title',{exact:true}).check();
  const destination=dialog.getByLabel('保存位置');await destination.selectOption({label:'/示例资料/自动资料'});
  await dialog.screenshot({path:path.join(stage,'source-config.png')});
  await dialog.getByRole('button',{name:'保存并导入'}).click();
  const saved=await wait(async()=>{const list=await req('online',{action:'list',platform:'api'});return list.value.sources?.find(row=>row.source.name==='浏览器验收')});
  assert.equal(saved.source.directory,nested);assert(!JSON.stringify(saved).includes(data));
  const done=await wait(async()=>{const list=await req('online',{action:'history',id:saved.source.id});return list.value?.[0]?.finished&&list.value[0]},35000);
  assert.equal(done.result.status,'success',JSON.stringify(done));
  const workspace=(await req('workspace')).value;
  assert(workspace.files.some(file=>file.name.endsWith('.md')));
  const checks=['原工作台数据源界面','飞书与 Lark 暂不开放','选择有写入权限的子目录','浏览器测试 API 和保存','后台成功导入并登记文件'];
  if(process.env.SAG_TEST_REPORT_DIR){
   fs.mkdirSync(process.env.SAG_TEST_REPORT_DIR,{recursive:true});
   fs.copyFileSync(path.join(stage,'source-config.png'),path.join(process.env.SAG_TEST_REPORT_DIR,'source-config.png'));
   fs.writeFileSync(path.join(process.env.SAG_TEST_REPORT_DIR,'browser-results.json'),JSON.stringify({
    candidate_sha256:createHash('sha256').update(fs.readFileSync(binary)).digest('hex'),source:'synthetic',checks},null,2)+'\n');
  }
  console.log('PASS: 原工作台 API 数据源配置和导入。');
 }finally{if(browser)await browser.close();if(app.exitCode===null){app.kill('SIGTERM');await once(app,'close')}await new Promise(r=>fixture.close(r))}
}
main().catch(error=>{console.error(error.stack);process.exitCode=1}).finally(()=>fs.rmSync(stage,{recursive:true,force:true}));
