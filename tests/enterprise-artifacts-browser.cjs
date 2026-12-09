const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const {spawn,execFileSync}=require('node:child_process');
const {randomUUID,createHash}=require('node:crypto');
const {createServer}=require('node:http');
const {once}=require('node:events');
const {chromium}=require('playwright-core');
const binary=path.resolve(process.argv[2]||'cli/target/debug/sag');
const stage=fs.mkdtempSync('/tmp/super-sag-artifact-browser-'),data=path.join(stage,'data'),password=randomUUID();
const env={...process.env,XDG_CONFIG_HOME:path.join(stage,'config'),APPDATA:path.join(stage,'config')};
function cli(args,input){return execFileSync(binary,['enterprise','--data-dir',data,...args],{input,encoding:'utf8',stdio:['pipe','pipe','pipe'],timeout:30000,env}).trim()}
async function wait(fn,timeout=30000){const until=Date.now()+timeout;while(Date.now()<until){try{const v=await fn();if(v)return v}catch{}await new Promise(r=>setTimeout(r,150))}throw Error('Timed out')}
async function main(){
 const tenant=cli(['init','--login','owner','--tenant','示例租户','--system-admin','--password-stdin'],password+'\n').split(' ').at(-1);
 const socket=createServer();socket.listen(0,'127.0.0.1');await once(socket,'listening');const port=socket.address().port;await new Promise(r=>socket.close(r));
 const url='http://127.0.0.1:'+port,fd=fs.openSync(path.join(stage,'server.log'),'w',0o600);
 const app=spawn(binary,['enterprise','--data-dir',data,'serve','--port',String(port)],{stdio:['ignore',fd,fd],env});fs.closeSync(fd);
 let browser;
 try{
  await wait(()=>fetch(url).then(r=>r.ok));
  const login=await fetch(url+'/enterprise/login',{method:'POST',headers:{Origin:url,'Content-Type':'application/json'},body:JSON.stringify({login:'owner',password})});
  assert.equal(login.status,200);let state=await login.json();const cookie=login.headers.get('set-cookie').split(';')[0];
  function headers(scoped=true){const value={Cookie:cookie,Origin:url};if(scoped){value['X-Sag-Tenant']=state.tenant_id;value['X-Sag-Scope']=String(state.scope_version)}return value}
  async function req(route,body,scoped=true){const h=headers(scoped);if(body!==undefined)h['Content-Type']='application/json';const r=await fetch(url+'/enterprise/'+route,{method:body===undefined?'GET':'POST',headers:h,...(body===undefined?{}:{body:JSON.stringify(body)})});return {status:r.status,value:await r.json()}}
  let r=await req('switch',{tenant_id:tenant,scope_version:state.scope_version},false);assert.equal(r.status,200);state=r.value;
  async function folder(name){const result=await req('folder/create',{name,parent_id:null,operation_id:randomUUID()});assert.equal(result.status,200);return result.value.folder_id}
  const source=await folder('演示交付'),destination=await folder('演示归档');
  const target={folder_id:source,name:'示例产物.md',operation_id:randomUUID()};
  const uploaded=await fetch(url+'/enterprise/upload?'+new URLSearchParams({target:JSON.stringify(target)}),{method:'POST',headers:headers(),body:'# 示例\n\n这是模拟产物。\n'});assert.equal(uploaded.status,200);
  browser=await chromium.launch({...(process.env.CHROMIUM_PATH ? {executablePath:process.env.CHROMIUM_PATH} : {}),args:['--no-sandbox']});
  const context=await browser.newContext({locale:'zh-CN',viewport:{width:1280,height:900},reducedMotion:'reduce'});
  const [name,value]=cookie.split('=');await context.addCookies([{name,value,url}]);const page=await context.newPage();await page.goto(url);
  await page.getByRole('button',{name:'设置',exact:true}).click();const settings=page.getByRole('dialog',{name:'设置'});
  await settings.getByRole('button',{name:'数据源',exact:true}).click();
  await settings.getByRole('button',{name:'导入 Codex 产物',exact:true}).click();
  const dialog=page.getByRole('dialog',{name:'导入 Codex 产物'});
  await dialog.getByLabel('交付目录').selectOption({label:'/演示交付'});
  await dialog.getByLabel('保存位置').selectOption({label:'/演示归档'});
  await dialog.getByText('示例产物.md',{exact:true}).waitFor();
  await dialog.screenshot({path:path.join(stage,'artifact-selection.png')});
  await dialog.getByRole('button',{name:'导入',exact:true}).click();
  await wait(async()=>{const w=(await req('workspace')).value;const folder=w.folders.find(f=>f.parent_id===destination&&f.name==='codex');return folder&&w.files.some(f=>f.folder_id===folder.id&&f.name==='示例产物.md')});
  await dialog.getByText('已归档 1 个产物',{exact:true}).waitFor();
  const checks=['原工作台 Agent 产物入口','按权限选择来源和保存目录','浏览器扫描和归档到受管文件'];
  if(process.env.SAG_TEST_REPORT_DIR){
   fs.mkdirSync(process.env.SAG_TEST_REPORT_DIR,{recursive:true});
   fs.copyFileSync(path.join(stage,'artifact-selection.png'),path.join(process.env.SAG_TEST_REPORT_DIR,'artifact-selection.png'));
   fs.writeFileSync(path.join(process.env.SAG_TEST_REPORT_DIR,'browser-results.json'),JSON.stringify({
    candidate_sha256:createHash('sha256').update(fs.readFileSync(binary)).digest('hex'),source:'synthetic',checks},null,2)+'\n');
  }
  console.log('PASS: 原工作台 Agent 产物扫描和归档。');
 }finally{if(browser)await browser.close();if(app.exitCode===null){app.kill('SIGTERM');await once(app,'close')}}
}
main().catch(error=>{console.error(error.stack);process.exitCode=1}).finally(()=>fs.rmSync(stage,{recursive:true,force:true}));
