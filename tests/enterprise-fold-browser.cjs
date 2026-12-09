// Exercise the original fold reader, progress and cancel in real Chromium.
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const {spawn,execFileSync}=require('node:child_process');
const {createHash,randomUUID}=require('node:crypto');
const {createServer}=require('node:http');
const {once}=require('node:events');
const {chromium}=require('playwright-core');

const binary=path.resolve(process.argv[2]||'cli/target/debug/sag');
const stage=fs.mkdtempSync('/tmp/sag-fold-browser-');
const data=path.join(stage,'data'),password=randomUUID();
const cli=(args,input)=>execFileSync(binary,['enterprise','--data-dir',data,...args],{input,encoding:'utf8',
  stdio:['pipe','pipe','pipe'],timeout:30000}).trim();
async function bind(server){server.listen(0,'127.0.0.1');await once(server,'listening');return server.address().port}
async function wait(fn,timeout=30000){const end=Date.now()+timeout;let last;while(Date.now()<end){
 try{last=await fn();if(last)return last}catch(error){last=error.message}await new Promise(r=>setTimeout(r,150))}throw Error('Timeout: '+String(last))}

async function main(){
 const tenant=cli(['init','--login','owner','--tenant','测试租户','--password-stdin'],password+'\n').split(' ').at(-1);
 const calls=[];
 const model=createServer(async(request,response)=>{
  try{
   const parts=[];for await(const part of request)parts.push(part);
   const value=JSON.parse(Buffer.concat(parts)),prompt=value.messages[1].content;calls.push(prompt);
   if(prompt.includes('DELAY_CANCEL'))await new Promise(resolve=>setTimeout(resolve,3000));
   if(response.destroyed)return;
   const units=[...prompt.matchAll(/\[U(\d+)\]/g)].map(match=>({id:'U'+match[1],role:'claim',takeaway:'示例结论',
    reason:'示例依据',topic:'示例',evidence:[0]}));
   const reply={section:{takeaway:'示例章节',topic:'示例'}};
   if(prompt.includes('Its units in reading order'))reply.units=units;
   response.writeHead(200,{'Content-Type':'text/event-stream'});
   response.end('data: '+JSON.stringify({choices:[{delta:{content:JSON.stringify(reply)},finish_reason:'stop'}]})+'\n\ndata: [DONE]\n\n');
  }catch(error){if(!response.headersSent)response.writeHead(500);response.end()}
 });
 const modelPort=await bind(model);
 cli(['configure-model','--tenant-id',tenant,'--kind','answer','--url',`http://127.0.0.1:${modelPort}/v1`,
  '--model','fixture','--key-stdin'],'fixture-only\n');
 const socket=createServer(),webPort=await bind(socket);await new Promise(resolve=>socket.close(resolve));
 const url='http://127.0.0.1:'+webPort,fd=fs.openSync(path.join(stage,'server.log'),'w',0o600);
 const app=spawn(binary,['enterprise','--data-dir',data,'serve','--port',String(webPort)],{stdio:['ignore',fd,fd]});fs.closeSync(fd);
 let browser;
 try{
  await wait(()=>fetch(url).then(response=>response.ok));
  const login=await fetch(url+'/enterprise/login',{method:'POST',headers:{Origin:url,'Content-Type':'application/json'},
    body:JSON.stringify({login:'owner',password})});assert.equal(login.status,200);
  let state=await login.json();const cookie=login.headers.get('set-cookie').split(';')[0];
  async function request(route,body,scoped=true){const headers={Cookie:cookie,Origin:url};
   if(scoped){headers['X-Sag-Tenant']=state.tenant_id;headers['X-Sag-Scope']=String(state.scope_version)}
   if(body!==undefined)headers['Content-Type']='application/json';const response=await fetch(url+'/enterprise/'+route,
    {method:body===undefined?'GET':'POST',headers,...(body===undefined?{}:{body:JSON.stringify(body)})});
   const value=await response.json();assert.equal(response.status,200,JSON.stringify(value));return value}
  state=await request('switch',{tenant_id:tenant,scope_version:state.scope_version},false);
  const folder=(await request('folder/create',{name:'验收文档',parent_id:null,operation_id:randomUUID()})).folder_id;
  async function upload(name,body){const target={folder_id:folder,name,operation_id:randomUUID()};
   const response=await fetch(url+'/enterprise/upload?'+new URLSearchParams({target:JSON.stringify(target)}),{method:'POST',
    headers:{Cookie:cookie,Origin:url,'X-Sag-Tenant':tenant,'X-Sag-Scope':String(state.scope_version)},body});
   assert.equal(response.status,200);return response.json()}
  const first=await upload('正常文档.md','# 正常文档\n\n这里是合成验收内容。\n');
  const second=await upload('DELAY_CANCEL.md','# DELAY_CANCEL\n\n用于停止折叠的合成内容。\n');
  await wait(async()=>{const w=await request('workspace');return [first.id,second.id].every(id=>w.files.some(file=>file.id===id&&file.indexed))},90000);
  browser=await chromium.launch({...(process.env.CHROMIUM_PATH ? {executablePath:process.env.CHROMIUM_PATH} : {}),args:['--no-sandbox','--no-proxy-server']});
  const context=await browser.newContext({locale:'zh-CN',viewport:{width:1280,height:900},reducedMotion:'reduce'});
  const [name,value]=cookie.split('=');await context.addCookies([{name,value,url}]);const page=await context.newPage();page.setDefaultTimeout(15000);await page.goto(url);
  const list=page.getByRole('region',{name:'文件列表'});
  await list.getByRole('button',{name:'正常文档.md',exact:true}).click();
  await page.locator('#rich-editor').getByText('这里是合成验收内容。').waitFor();
  await page.getByRole('button',{name:'折叠',exact:true}).click();
  const frame=page.frameLocator('iframe[title="阅读层级"]');await frame.locator('#doc').waitFor();
  await frame.locator('#doc').getByText(/合成验收内容|示例结论/).first().waitFor();
  assert(calls.length>0,'local model was not called');
  if(process.env.SAG_TEST_REPORT_DIR)await page.screenshot({path:path.join(process.env.SAG_TEST_REPORT_DIR,'fold-reader.png')});
  await page.locator('.document-fold-toggle').click();
  await page.locator('#rich-editor').waitFor();
  const firstCalls=calls.length;
  await page.locator('.document-fold-toggle').click();await frame.locator('#doc').waitFor();assert.equal(calls.length,firstCalls);
  await page.locator('.document-fold-toggle').click();await page.getByTitle('返回文件夹',{exact:true}).click();
  await list.getByRole('button',{name:'DELAY_CANCEL.md',exact:true}).click();
  await page.locator('#rich-editor').getByText('用于停止折叠的合成内容。').waitFor();
  await page.getByRole('button',{name:'折叠',exact:true}).click();
  await page.getByRole('button',{name:'停止折叠',exact:true}).click();
  await page.getByRole('alert').filter({hasText:'折叠已停止'}).waitFor();
  if(process.env.SAG_TEST_REPORT_DIR)fs.writeFileSync(path.join(process.env.SAG_TEST_REPORT_DIR,'browser-results.json'),JSON.stringify({
   candidate_sha256:createHash('sha256').update(fs.readFileSync(binary)).digest('hex'),source:'synthetic',model:'local fixture',
   checks:['原阅读器折叠','切换关闭和缓存复用','停止折叠']},null,2)+'\n');
  console.log('PASS: 原阅读器折叠、缓存复用与停止操作。');
 }finally{if(browser)await browser.close();if(app.exitCode===null){app.kill('SIGTERM');await once(app,'close')}
  await new Promise(resolve=>model.close(resolve));fs.rmSync(stage,{recursive:true,force:true})}
}
main().catch(error=>{console.error(error.stack);process.exitCode=1});
