// Synthetic end-to-end check for source figures, tenant authorization and revocation.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const {spawn,execFileSync} = require('node:child_process');
const {createHash,randomUUID} = require('node:crypto');
const {createServer} = require('node:http');
const {once} = require('node:events');
const {chromium} = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');

const binary = path.resolve(process.argv[2] || 'cli/target/debug/sag');
const stage = fs.mkdtempSync(path.join(os.tmpdir(),'sag-figure-e2e-'));
const data = path.join(stage,'data');
const password = randomUUID();
const marker = 'FigureMarker97';
const question = `${marker} 的变化是什么？`;
const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aOZsAAAAASUVORK5CYII=','base64');
const modelInputs = [];
let server, browser, origin;
const cli = (args,input) => execFileSync(binary,['enterprise','--data-dir',data,...args],{
  input,encoding:'utf8',timeout:60000,stdio:['pipe','pipe','pipe'],
  env:{...process.env,XDG_CONFIG_HOME:path.join(stage,'config'),APPDATA:path.join(stage,'config')},
}).trim();
async function waitFor(fn,timeout=90000) {
  const deadline=Date.now()+timeout; let last;
  while(Date.now()<deadline){try{last=await fn();if(last)return last}catch(error){last=error.message}await new Promise(resolve=>setTimeout(resolve,150))}
  throw Error('timeout: '+String(last));
}
async function freePort(){const server=createServer();server.listen(0,'127.0.0.1');await once(server,'listening');const port=server.address().port;await new Promise(resolve=>server.close(resolve));return port}
const model=createServer(async(request,response)=>{
  try {
    const chunks=[];for await(const chunk of request)chunks.push(chunk);
    const input=JSON.parse(Buffer.concat(chunks));
    const tools=input.messages.filter(message=>message.role==='tool');
    modelInputs.push(tools.map(message=>String(message.content)));
    response.writeHead(200,{'Content-Type':'text/event-stream','Cache-Control':'no-cache'});
    const frame=(delta,finish_reason=null)=>response.write('data: '+JSON.stringify({choices:[{index:0,delta,finish_reason}]})+'\n\n');
    if(!tools.length)frame({role:'assistant',tool_calls:[{index:0,id:'find-evidence',type:'function',function:{name:'sag2_grep',arguments:JSON.stringify({query:marker,length:15})}}]},'tool_calls');
    else {assert(tools.some(message=>String(message.content).includes(marker)));frame({role:'assistant',content:`${marker} 逐步增长。[1]`},'stop');}
    response.end('data: [DONE]\n\n');
  } catch(error) {if(!response.headersSent)response.writeHead(500);response.end(String(error));}
});
class Session {
  constructor(cookie,state){this.cookie=cookie;this.state=state}
  headers(scoped=true){return {Cookie:this.cookie,Origin:origin,...(scoped?{'X-Sag-Tenant':this.state.tenant_id,'X-Sag-Scope':String(this.state.scope_version)}:{})}}
  async request(route,body,scoped=true){const headers=this.headers(scoped);if(body!==undefined)headers['Content-Type']='application/json';
    const response=await fetch(origin+'/enterprise/'+route,{method:body===undefined?'GET':'POST',headers,body:body===undefined?undefined:JSON.stringify(body)});
    return {status:response.status,value:await response.json()};}
  async select(tenant){const result=await this.request('switch',{tenant_id:tenant,scope_version:this.state.scope_version},false);assert.equal(result.status,200,JSON.stringify(result));this.state=result.value}
  async upload(folder_id,name,body,replace){const target={folder_id,name,operation_id:randomUUID(),replace};
    const response=await fetch(origin+'/enterprise/upload?'+new URLSearchParams({target:JSON.stringify(target)}),{method:'POST',headers:this.headers(),body});
    const value=await response.json();assert.equal(response.status,200,JSON.stringify(value));return value;}
}
async function sign(login){const response=await fetch(origin+'/enterprise/login',{method:'POST',headers:{Origin:origin,'Content-Type':'application/json'},body:JSON.stringify({login,password})});
  const state=await response.json();assert.equal(response.status,200,JSON.stringify(state));return new Session(response.headers.get('set-cookie').split(';')[0],state)}
async function good(promise){const result=await promise;assert.equal(result.status,200,JSON.stringify(result));return result.value}
(async()=>{
  const tenant=cli(['init','--login','owner','--tenant','合成租户甲','--password-stdin'],password+'\n').split(' ').at(-1);
  const otherTenant=randomUUID();
  cli(['add-user','--login','reader','--password-stdin'],password+'\n');
  cli(['add-user','--login','manager','--password-stdin'],password+'\n');
  cli(['add-tenant','--tenant-id',otherTenant,'--tenant','合成租户乙','--owner','owner']);
  model.listen(0,'127.0.0.1');await once(model,'listening');
  cli(['configure-model','--tenant-id',tenant,'--kind','answer','--url',`http://127.0.0.1:${model.address().port}/v1`,'--model','fixture-answer','--key-stdin'],'fixture-key\n');
  const port=await freePort();origin=`http://127.0.0.1:${port}`;
  const gates=process.env.SAG_TEST_DOWNLOAD_REVOCATION==='1'?path.join(stage,'gates'):undefined;
  if(gates)fs.mkdirSync(gates);
  async function startServer(){
    const log=fs.openSync(path.join(stage,'server.log'),'a',0o600);
    server=spawn(binary,['enterprise','--data-dir',data,'serve','--port',String(port)],{stdio:['ignore',log,log],env:{...process.env,...(gates?{SAG_TEST_DOWNLOAD_GATE_DIR:gates}:{})}});fs.closeSync(log);
    await waitFor(()=>fetch(origin).then(response=>response.ok));
  }
  await startServer();
  const restart=async()=>{
    server.kill('SIGTERM');
    await once(server,'close');
    await startServer();
  };
  const owner=await sign('owner');await owner.select(tenant);
  const reader=await sign('reader');
  const member=(await good(owner.request('invite',{login:'reader'}))).member_id;
  reader.state=await good(reader.request('accept',{member_id:member},false));await reader.select(tenant);
  const folder=(await good(owner.request('folder/create',{name:'合成资料',parent_id:null,operation_id:randomUUID()}))).folder_id;
  await good(owner.request('folder/permissions',{folder_id:folder,custom:true,
    acl_version:(await good(owner.request('folder/permissions?folder_id='+folder))).acl_version,grants:[{member_id:owner.state.member_id,level:3},{member_id:member,level:1}]}));
  const source=await owner.upload(folder,'report.md',`# 合成报告\n\n${marker} 逐步增长。 ![趋势图](chart.png)\n`);
  const picture=await owner.upload(folder,'chart.png',png);
  await waitFor(async()=> (await good(owner.request('workspace'))).files.some(file=>file.id===source.id&&file.indexed));
  const response=await fetch(origin+'/enterprise/ask',{method:'POST',headers:{...owner.headers(),'Content-Type':'application/json'},body:JSON.stringify({question})});
  assert.equal(response.status,200,await response.clone().text());
  const frames=(await response.text()).split('\n').filter(Boolean).map(JSON.parse);
  assert(!frames.some(frame=>frame.type==='error'),JSON.stringify(frames));
  const result=frames.find(frame=>frame.type==='complete')?.value;assert(result,JSON.stringify(frames));
  assert(!JSON.stringify(result).includes(stage),'server paths leaked to browser');
  assert(modelInputs.some(tools=>tools.some(text=>text.includes(marker))),'model did not receive evidence');
  assert(modelInputs.every(tools=>tools.every(text=>!text.includes(stage)&&!text.includes('.sag-figures'))),'server paths leaked to model');
  const candidate=result.conversation.messages.at(-1).evidence.find(item=>item.figures?.length);
  assert(candidate,JSON.stringify(result.conversation.messages.at(-1).evidence));
  const figure=candidate.figures[0];assert(figure.path.startsWith('figure:'),figure.path);
  const [file_id,revision,image_id]=figure.path.slice('figure:'.length).split('/');
  assert.equal(file_id,source.id);assert.equal(revision,String(source.revision));
  const route='figure?'+new URLSearchParams({file_id,revision,image_id});
  assert((await good(owner.request(route))).data_url.startsWith('data:image/png;base64,'));
  assert((await good(reader.request(route))).data_url.startsWith('data:image/png;base64,'));
  const other=await sign('owner');await other.select(otherTenant);assert.notEqual((await other.request(route)).status,200);
  browser=await chromium.launch({headless:true,...(process.env.CHROMIUM_PATH?{executablePath:process.env.CHROMIUM_PATH}:{}),args:['--no-sandbox','--no-proxy-server']});
  const context=await browser.newContext({locale:'zh-CN',viewport:{width:1280,height:900}});
  const [name,value]=owner.cookie.split('=');await context.addCookies([{name,value,url:origin}]);
  const page=await context.newPage(), errors=[];page.on('pageerror',error=>errors.push(error.message));
  await page.goto(origin);
  await page.getByRole('button',{name:'企业管理',exact:true}).waitFor();
  await page.locator('.workspace-switch').getByRole('button',{name:'问答',exact:true}).click();
  await page.locator('.composer textarea').waitFor();
  page.on('response',res=>{ if(res.url().includes('/enterprise/figure')) console.log('figure response',res.status()) });
  await page.locator(`[title="${question}"]`).click();
  const inline=page.locator('.answer-text .inline-figure-button').first();
  const rendered=inline.locator('img[src^="data:image/"]');
  await rendered.waitFor({timeout:30000});
  assert(await rendered.evaluate(img=>img.decode().then(()=>img.naturalWidth>0)));
  await inline.click();await page.locator('.figure-viewer-stage img').waitFor();
  await page.locator('.figure-viewer-top button').click();await page.locator('.answer-text [data-citation]').first().click();
  await page.locator('.citation-figures .figure-thumb img[src^="data:image/"]').waitFor();
  assert.deepEqual(errors,[]);
  if(process.env.SAG_TEST_REPORT_DIR)await page.screenshot({path:path.join(process.env.SAG_TEST_REPORT_DIR,'enterprise-figure.png')});
  await context.close();
  await require('./enterprise-download-policy.cjs')({
    browser,origin,password,owner,reader,other,member,tenant,folder,picture,source,png,
    marker,route,sign,good,waitFor,gates,data,restart,
  });
  await good(owner.request('folder/permissions',{folder_id:folder,custom:true,
    acl_version:(await good(owner.request('folder/permissions?folder_id='+folder))).acl_version,grants:[{member_id:owner.state.member_id,level:3}]}));
  assert.notEqual((await reader.request(route)).status,200,'revoked reader can still load a figure');
  assert.equal((await owner.request(route)).status,200);
  if(process.env.SAG_TEST_REPORT_DIR)fs.writeFileSync(path.join(process.env.SAG_TEST_REPORT_DIR,'enterprise-figure.json'),JSON.stringify({
    binary_sha256:createHash('sha256').update(fs.readFileSync(binary)).digest('hex'),source:'synthetic',model:'local fixture',
    checks:['indexed Markdown image','persisted cited answer','browser gallery and source panel','tenant isolation','directory revocation','no server paths to model or browser']},null,2)+'\n');
  console.log('PASS: 企业插图问答、浏览器交互、跨租户隔离和撤权后拒绝访问。');
})().catch(error=>{console.error(error.stack);process.exitCode=1})
.finally(async()=>{if(browser)await browser.close();if(server&&server.exitCode===null){server.kill('SIGTERM');await once(server,'close')}if(model.listening)await new Promise(resolve=>model.close(resolve));fs.rmSync(stage,{recursive:true,force:true})});
