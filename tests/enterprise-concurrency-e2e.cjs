const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const {spawn,execFileSync}=require('node:child_process');
const {randomUUID}=require('node:crypto');
const {createServer}=require('node:net');
const {once}=require('node:events');
const {chromium}=require('playwright-core');
const binary=path.resolve(process.env.SAG_TEST_BINARY||'src-tauri/bin/development/sag');
const stage=fs.mkdtempSync('/tmp/super-sag-concurrency-');
const data=path.join(stage,'data');
const pass=randomUUID();
function cli(args,input){return execFileSync(binary,['enterprise','--data-dir',data,...args],{input,encoding:'utf8',stdio:['pipe','pipe','pipe'],timeout:30000}).trim();}
async function port(){const s=createServer();s.listen(0,'127.0.0.1');await once(s,'listening');const n=s.address().port;await new Promise(r=>s.close(r));return n;}
async function wait(url){for(let i=0;i<100;i++){if(await fetch(url).then(r=>r.ok).catch(()=>false))return;await new Promise(r=>setTimeout(r,100))}throw Error('service unavailable')}
class Session{
 constructor(url,cookie,state){this.url=url;this.cookie=cookie;this.state=state}
 async req(route,body,scoped=false){
  const headers={Cookie:this.cookie,Origin:this.url};if(scoped){headers['X-Sag-Tenant']=this.state.tenant_id;headers['X-Sag-Scope']=String(this.state.scope_version)}
  if(body!==undefined)headers['Content-Type']='application/json';
  const r=await fetch(this.url+'/enterprise/'+route,{method:body===undefined?'GET':'POST',headers,...(body===undefined?{}:{body:JSON.stringify(body)})});
  return {status:r.status,value:await r.json()};
 }
 async select(tenant_id){const r=await this.req('switch',{tenant_id,scope_version:this.state.scope_version});assert.equal(r.status,200,JSON.stringify(r.value));this.state=r.value;}
}
async function sign(url,login){const r=await fetch(url+'/enterprise/login',{method:'POST',headers:{Origin:url,'Content-Type':'application/json'},body:JSON.stringify({login,password:pass})});assert.equal(r.status,200);return new Session(url,r.headers.get('set-cookie').split(';')[0],await r.json())}
const endpoint='platform/concurrency';
const out=process.env.SAG_CONCURRENCY_SCREENS;
const button=(p,name)=>p.getByRole('button',{name,exact:true});
async function until(check){
 for(let i=0;i<100;i++){
  if(await check())return;
  await new Promise(r=>setTimeout(r,80));
 }
 throw Error('timeout waiting for concurrency state');
}
function sql(statement){
 return JSON.parse(execFileSync('python3',['-c',`import json,sqlite3,sys
with sqlite3.connect(sys.argv[1]) as db:
 print(json.dumps(list(db.execute(sys.argv[2]))))`,path.join(data,'control.sqlite'),statement],{encoding:'utf8'}));
}
async function stream(session,status=200){
 const controller=new AbortController();
 const r=await fetch(session.url+'/enterprise/events',{signal:controller.signal,headers:{
  Cookie:session.cookie,Origin:session.url,'X-Sag-Tenant':session.state.tenant_id,'X-Sag-Scope':String(session.state.scope_version)
 }});
 assert.equal(r.status,status);
 if(status===429){
  assert.equal(r.headers.get('retry-after'),'1');
  assert.equal((await r.json()).error.code,'busy');
 }else{
  assert.match(new TextDecoder().decode((await r.body.getReader().read()).value),/connected/);
 }
 return ()=>controller.abort();
}
async function main(){
 const alpha=cli(['init','--login','owner','--tenant','研发部','--password-stdin','--system-admin'],pass+'\n').split(' ').at(-1);
 cli(['add-user','--login','finance-owner','--password-stdin'],pass+'\n');
 const beta=randomUUID();
 cli(['add-tenant','--tenant-id',beta,'--tenant','财务部','--owner','finance-owner']);
 let server,url,admin,other,browser;
 async function start(limit){
  const address=await port();
  url='http://127.0.0.1:'+address;
  const env={...process.env};
  if(limit)env.SAG_ENTERPRISE_HTTP_CONNECTION_LIMIT=String(limit);
  else delete env.SAG_ENTERPRISE_HTTP_CONNECTION_LIMIT;
  const log=fs.openSync(path.join(stage,'server.log'),'a',0o600);
  server=spawn(binary,['enterprise','--data-dir',data,'serve','--port',String(address)],{env,stdio:['ignore',log,log]});
  fs.closeSync(log);await wait(url);
  admin=await sign(url,'owner');other=await sign(url,'finance-owner');
  await admin.select(alpha);await other.select(beta);
 }
 async function stop(){
  if(server&&server.exitCode===null){const exit=once(server,'exit');server.kill('SIGTERM');await exit;}
 }
 async function report(){
  const r=await admin.req(endpoint);assert.equal(r.status,200);return r.value;
 }
 async function row(id=alpha){return (await report()).tenants.find(x=>x.tenant_id===id)}
 async function change(limit,version,expected=200){
  const r=await admin.req(endpoint,{tenant_id:alpha,limit,version});
  assert.equal(r.status,expected,JSON.stringify(r.value));return r.value;
 }
 try{
  await start();
  assert.equal((await other.req(endpoint)).status,403);
  assert.equal((await other.req(endpoint,{tenant_id:beta,limit:1,version:0})).status,403);
  assert.equal((await admin.req(endpoint,{tenant_id:randomUUID(),limit:1,version:0})).status,404);
  assert.equal((await report()).global_limit,1020);
  assert.equal((await row()).effective_limit,1018);
  for(const n of [-1,1.5,'1',null,1019,65535,65536])await change(n,0,400);
  assert.equal((await change(1018,0)).version,1);
  assert.equal((await change(1018,1)).version,1);
  await change(2,0,409);
  const race=await Promise.all([8,9].map(limit=>admin.req(endpoint,{tenant_id:alpha,limit,version:1})));
  assert.deepEqual(race.map(r=>r.status).sort(),[200,409]);
  sql("CREATE TRIGGER fail BEFORE INSERT ON audit_logs WHEN NEW.action='concurrency_limit_changed' BEGIN SELECT RAISE(ABORT,'test'); END");
  await change(2,2,503);
  assert.equal((await row()).version,2);
  assert.equal(sql("SELECT version FROM tenant_concurrency WHERE version>0")[0][0],2);
  sql('DROP TRIGGER fail');
  console.log('PASS administrator, ownership, bounds, competing writers, rollback on failed audit');
  await change(3,2);
  const open=[await stream(admin),await stream(admin),await stream(admin)];
  await stream(admin,429);
  const finance=await stream(other);
  assert.equal((await report()).active_requests,4);
  assert.equal((await row(beta)).active_requests,1);
  await change(1,3);
  assert.equal((await row()).active_requests,3);
  await stream(admin,429);
  open.forEach(close=>close());
  await until(async()=>!(await row()).active_requests);
  const one=await stream(admin);
  await stream(admin,429);
  const details=(await row()).history;
  assert.deepEqual([details.peak,details.reached,details.denied,details.reason],[3,2,3,'tenant']);
  assert.equal((await row(beta)).history.denied,0);
  console.log('PASS live streams, lowering below usage, release, two departments and 429');
  browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox','--no-proxy-server']});
  const errors=[];
  for(const en of [false,true]){
   const page=await browser.newPage({locale:en?'en-US':'zh-CN',viewport:{width:1280,height:930}});
   page.setDefaultTimeout(10000);page.on('pageerror',err=>errors.push(err.name));
   await page.goto(url);await page.fill('#enterprise-user','owner');await page.fill('#enterprise-password',pass);
   await page.locator('.login-card button.primary').click();
   await button(page,en?'System administration':'系统管理').click();
   await button(page.locator('.management nav'),en?'Department concurrency':'部门并发').click();
   const department=page.locator('.concurrency section').filter({hasText:'研发部'});
   await department.getByText('1 / 1',{exact:true}).waitFor();
   await button(department,en?'Set limit':'设置上限').click();
   const input=department.locator('input');
   const save=button(department,en?'Save limit':'保存上限');
   for(const bad of ['-1','1.1','','1019']){await input.fill(bad);assert(await save.isDisabled());}
   await input.fill('5');
   if(out){
    fs.mkdirSync(out,{recursive:true});
    await page.screenshot({path:path.join(out,en?'enterprise-concurrency-en.png':'enterprise-concurrency.png'),animations:'disabled'});
   }
   await page.setViewportSize({width:320,height:760});
   assert(await page.locator('.management .settings-content').evaluate(el=>el.scrollWidth<=el.clientWidth+1));
   await save.click();
   await department.getByText('1 / 5',{exact:true}).waitFor();
   const second=await stream(admin);
   await department.getByText('2 / 5',{exact:true}).waitFor();
   second();
   await department.getByText('1 / 5',{exact:true}).waitFor();
   await button(department,en?'Set limit':'设置上限').click();
   await input.fill('0');await save.click();
   await department.getByText('1 / 1018',{exact:true}).waitFor();
   await change(1,(await row()).version);
   await page.setViewportSize({width:1280,height:930});
   await button(page,en?'Help center':'帮助中心').click();
   await page.locator('.enterprise-help article').getByText(/concurrency_reached/).waitFor();
   await page.close();
  }
  assert.deepEqual(errors,[]);
  await browser.close();browser=null;
  one();finance();
  await until(async()=>!(await report()).active_requests);
  console.log('PASS real Chromium in Chinese and English, 320px, editing, auto refresh, restore default and help');
  const deniedLog=await admin.req('platform/audit?tenant_id='+alpha+'&action=concurrency_denied');
  assert.equal(deniedLog.status,200);
  assert.equal(deniedLog.value.items.length,3);
  assert(deniedLog.value.items.every(e=>e.result==='denied'&&e.resource_id.includes('reason=tenant')));
  const limitLog=await admin.req('platform/audit?tenant_id='+alpha+'&action=concurrency_limit_changed');
  assert.equal(limitLog.status,200);
  assert.equal(limitLog.value.items.length,10);
  assert(limitLog.value.items.every(e=>e.actor_type==='user'));
  assert.equal((await other.req('audit?tenant_id='+alpha+'&action=concurrency_denied',undefined,true)).status,403);
  assert.equal((await other.req('audit?action=concurrency_denied',undefined,true)).value.items.length,0);
  console.log('PASS audit queries by department and action, no cross-department audit access');
  await stop();await start(8);
  let a=await row();
  assert.equal(a.active_requests,0);
  assert.equal(a.limit,1);
  assert.equal(a.history.peak,3);
  assert.equal(a.history.denied,3);
  assert.equal(a.history.reached,2);
  assert.equal((await row(beta)).effective_limit,5);
  await change(0,a.version);
  const many=await Promise.all(Array.from({length:5},()=>stream(admin)));
  const sixth=await stream(other);
  await stream(other,429);
  assert.equal((await row(beta)).history.reason,'global');
  assert.equal((await report()).active_requests,6);
  sixth();
  many.forEach(close=>close());
  await until(async()=>!(await report()).active_requests);
  await stop();
  const denials=sql("SELECT resource_id FROM audit_logs WHERE action='concurrency_denied' ORDER BY id");
  assert.equal(denials.length,4);
  assert.match(denials[0][0],/reason=tenant active=3 limit=3/);
  assert.match(denials[3][0],/reason=global/);
  const hits=sql("SELECT resource_id FROM audit_logs WHERE action='concurrency_reached'");
  assert.equal(hits.reduce((sum,[r])=>sum+Number(r.match(/hits=(\d+)/)[1]),0),3);
  assert.equal(sql("SELECT count(*) FROM audit_logs WHERE action='concurrency_limit_changed'")[0][0],11);
  console.log('PASS restart, persisted peak, no phantom requests, global busy and grouped audit');
  await start();
  await change(1018,(await row()).version);
  await stop();await start(8);
  const clamped=await row();
  assert.equal(clamped.limit,1018);
  assert.equal(clamped.effective_limit,5);
  await stop();await start();
  assert.equal((await row()).effective_limit,1018);
  console.log('PASS lower listener limit clamps stored policy and restoring the listener keeps the setting');
  browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox','--no-proxy-server']});
  const page=await browser.newPage({locale:'zh-CN'});
  page.setDefaultTimeout(10000);
  const attempts=[];
  page.on('response',res=>{
   if(new URL(res.url()).pathname==='/enterprise/events')attempts.push({status:res.status(),time:Date.now()});
  });
  // Complete login first. Hold the first event request until the test occupies the department limit.
  let resume;
  await page.route('**/enterprise/events',route=>new Promise(resolve=>{
   resume=()=>resolve(route.continue());
  }),{times:1});
  await page.goto(url);
  await page.fill('#enterprise-user','owner');
  await page.fill('#enterprise-password',pass);
  await page.locator('.login-card button.primary').click();
  await page.locator('#enterprise-tenant').selectOption(alpha);
  await until(()=>Boolean(resume));
  const held=await stream(admin);
  await change(1,(await row()).version);
  resume();
  await until(()=>attempts.length>=2);
  assert.deepEqual(attempts.map(a=>a.status),[429,429]);
  assert(attempts[1].time-attempts[0].time>=950);
  held();
  await until(()=>attempts.some(a=>a.status===200));
  assert(attempts[2].time-attempts[1].time>=1950);
  assert.equal((await row()).active_requests,1);
  console.log('PASS real Chromium retry and recovery',attempts.map(a=>[a.status,a.time-attempts[0].time]));
  await page.close();
  await until(async()=>!(await row()).active_requests);

 }finally{await browser?.close();await stop();}
}
main().catch(err=>{console.error(err);process.exitCode=1}).finally(()=>fs.rmSync(stage,{recursive:true,force:true}));
