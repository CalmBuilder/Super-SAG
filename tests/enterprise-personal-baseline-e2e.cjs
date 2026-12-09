const fs=require('node:fs');
const os=require('node:os');
const path=require('node:path');
const {spawn,spawnSync,execFile,execFileSync}=require('node:child_process');
const {randomUUID,createHash}=require('node:crypto');
const {once}=require('node:events');
const runAsync=require('node:util').promisify(execFile);
const {createServer}=require('node:http');
const {createInterface}=require('node:readline');
const assert=require('node:assert/strict');
const {chromium}=require('playwright-core');
const stage=fs.mkdtempSync(path.join(os.tmpdir(),'sag-personal-parity-'));
const base=path.resolve(process.env.SAG_BASELINE_BINARY||'qa/enterprise-acceptance/v15-personal-baseline/sag');
const next=path.resolve(process.env.SAG_TEST_BINARY||'src-tauri/bin/development/sag');
const originals=path.join(stage,'originals');fs.mkdirSync(originals);fs.mkdirSync(path.join(originals,'空目录'));
fs.writeFileSync(path.join(originals,'例行巡查.md'),'# 巡查数据\n\n巡查标记，巡查确认：桥梁 97 米。\n');
fs.writeFileSync(path.join(originals,'其他记载.md'),'# 另一个事项\n\n本周记录巡查标记，步道维护 17 米。\n');
execFileSync('python',['-c',`from openpyxl import Workbook
from pathlib import Path
import sys
w=Workbook();s=w.active;s.title='巡查表';s.append(['区域','记录','数值']);s.append(['甲','公开指标词',97]);s.append(['乙','隐藏指标词',18]);s.row_dimensions[3].hidden=True;w.save(sys.argv[1])`,path.join(originals,'巡查表.xlsx')]);
function command(exe,data,args,input){return execFileSync(exe,args,{env:{...process.env,SAG_DATA_DIR:data},encoding:'utf8',input,timeout:25000,stdio:['pipe','pipe','pipe']}).trim();}
function raw(exe,data,args){return spawnSync(exe,args,{env:{...process.env,SAG_DATA_DIR:data},encoding:'utf8',timeout:14000});}
async function bind(server){server.listen(0,'127.0.0.1');await once(server,'listening');return server.address().port;}
function norm(value,data){
  if(Array.isArray(value))return value.map(v=>norm(v,data));
  if(value&&typeof value==='object')return Object.fromEntries(Object.entries(value)
    .filter(([k])=>!['elapsed_ms','pid','build_id','duration','duration_ms'].includes(k))
    .map(([k,v])=>[k,norm(v,data)]));
  return typeof value==='string'?value.replaceAll(data,'<data>'):value;
}
const scores=[];
const decisions=createServer(async (req,res)=>{
  const frames=[];for await(const chunk of req)frames.push(chunk);
  const value=JSON.parse(Buffer.concat(frames));scores.push(value);
  const answers=Object.fromEntries(Object.keys(value.questions).map(key=>[key,{type:'noul',noul:0.71}]));
  res.writeHead(200,{'Content-Type':'application/json'});res.end(JSON.stringify({answers}));
});
async function waitFor(fn){for(let i=0;i<100;i++){try{if(await fn())return;}catch{}await new Promise(r=>setTimeout(r,120));}throw Error('service timed out');}
async function mcpCall(data){
 const child=spawn(next,['mcp','--stdio','--data-dir',data],{stdio:['pipe','pipe','pipe']});
 const responses=new Map();
 const reader=createInterface({input:child.stdout});
 reader.on('line',line=>{const value=JSON.parse(line);responses.set(value.id,value);});
 const send=(id,method,params={})=>child.stdin.write(JSON.stringify({jsonrpc:'2.0',...(id?{id}:{}),method,params})+'\n');
 try{
  send(1,'initialize',{protocolVersion:'2025-03-26',capabilities:{},clientInfo:{name:'acceptance',version:'1'}});
  await waitFor(()=>responses.has(1));assert(responses.get(1).result);
  send(null,'notifications/initialized');send(2,'tools/list');
  await waitFor(()=>responses.has(2));assert(responses.get(2).result.tools.some(t=>t.name==='search'));
  send(3,'tools/call',{name:'search',arguments:{query:'巡查标记',mode:'fast'}});
  await waitFor(()=>responses.has(3));const value=responses.get(3).result;assert(value&&!value.isError);assert(JSON.stringify(value).includes('97'));
  return value;
 }finally{child.stdin.end();child.kill('SIGTERM');}
}
(async()=>{
 const port=await bind(decisions),results=[];
 const latestPersonal=path.join(stage,'personal-next');
 let browser,personalRunning=false;
 try{
  for(const [label,exe,data] of [['baseline',base,path.join(stage,'personal-base')],['candidate',next,latestPersonal]]){
   const init=command(exe,data,['add',originals]);
   const defaultHidden=raw(exe,data,['--fast','-c','隐藏指标词',originals,'--json']);
   // The user explicitly requested this one default change from the 669 baseline.
   assert.equal(defaultHidden.stdout.includes('隐藏指标词'),label==='candidate');
   if(label==='baseline'){
    // Start the new personal service on an existing 669 library that never
    // recorded a choice. Startup must rebuild it without a manual add/reindex.
    raw(exe,data,['service','stop']);
    const socket=createServer();const webPort=await bind(socket);socket.close();
    const origin='http://127.0.0.1:'+webPort;
    command(next,data,['api','web','start','--host','127.0.0.1','--port',String(webPort)]);
    try{
     await waitFor(async()=>(await fetch(origin)).ok);
     await waitFor(()=>raw(next,data,['--fast','-c','隐藏指标词',originals,'--json']).stdout.includes('隐藏指标词'));
    }finally{command(next,data,['service','stop']);}
    command(exe,data,['add',originals]);
   }
   command(exe,data,['config','--url','http://127.0.0.1:'+port+'/v1','--model','fixture-decision','--auth','none','--enable']);
   const query=(...args)=>norm(JSON.parse(command(exe,data,[...args,'--json'])),data);
   const fk=query('--fast','-c','巡查标记',originals);
   const {stdout}=await runAsync(exe,['--hops','0','-c','巡查标记',originals,'--json'],{env:{...process.env,SAG_DATA_DIR:data},encoding:'utf8',timeout:25000});
   const deep=norm(JSON.parse(stdout),data);
   const xlsx=query('--fast','-c','公开指标词',originals);
   assert(JSON.stringify(fk).includes('97'));assert(JSON.stringify(deep).includes('97'));
   assert(JSON.stringify(xlsx).includes('公开指标词'));
   fs.writeFileSync(path.join(originals,'例行巡查.md'),'# 巡查数据\n\n巡查标记，巡查确认：桥梁 97 米。\n增量证据词。\n');
   command(exe,data,['add',originals]);
   const incremental=query('--fast','-c','增量证据词',originals);assert(JSON.stringify(incremental).includes('增量证据词'));
   const filename=path.join(originals,'例行巡查.md');
   command(exe,data,['remove',filename]);assert(fs.existsSync(filename));
   const removed=raw(exe,data,['--fast','增量证据词',originals,'--json']);assert(!removed.stdout.includes('例行巡查.md'));
   command(exe,data,['add',filename]);const restore=query('--fast','-c','增量证据词',originals);
   assert(JSON.stringify(restore).includes('增量证据词'));
   fs.writeFileSync(filename,'# 巡查数据\n\n巡查标记，巡查确认：桥梁 97 米。\n');
   command(exe,data,['add',originals]);
   results.push({label,init,fk,deep,xlsx,incremental,restore});
  }
  for(const key of ['fk','deep','xlsx','incremental','restore'])assert.deepEqual(results[0][key],results[1][key],key);
  assert.equal(scores.length,2);
  // Candidate IDs depend on index insertion order; compare their actual scoring
  // payloads rather than treating those generated IDs as business data.
  const scoringPayload=value=>({...value,questions:Object.values(value.questions).map(item=>JSON.stringify(item)).sort()});
  assert.deepEqual(scoringPayload(scores[0]),scoringPayload(scores[1]));
  console.log('C09 基线与候选个人库的 FTS5、SAG2 评分输入、正文、行号、增量和移除恢复一致');
  const tools=await mcpCall(latestPersonal);
  console.log('C08 本机 stdio MCP 协商与快速检索通过');
  const inspect=createServer();const listen=await bind(inspect);inspect.close();
  command(next,latestPersonal,['api','web','access-code','on']);
  command(next,latestPersonal,['api','web','start','--host','127.0.0.1','--port',String(listen)]);personalRunning=true;
  const entry='http://127.0.0.1:'+listen;
  await waitFor(async()=> (await fetch(entry)).ok);
  browser=await chromium.launch({...(process.env.CHROMIUM_PATH ? {executablePath:process.env.CHROMIUM_PATH} : {}),args:['--no-sandbox']});
  const page=await browser.newPage({locale:'zh-CN'});
  await page.goto(entry);
  const output=command(next,latestPersonal,['api','web','code']);
  let code=output;
  try{code=JSON.parse(output).code;}catch{}
  await page.getByLabel('网页访问码',{exact:true}).fill(code);
  await page.getByRole('button',{name:'进入知识库'}).click();
  await page.getByText('originals',{exact:true}).first().waitFor();
  assert.equal(await page.locator('html').getAttribute('data-sag-enterprise'),null);
  console.log('C08 个人浏览器使用访问码登录并显示原版目录');
  async function hiddenSetting(expected,target){
   await page.getByRole('button',{name:'设置',exact:true}).click();
   const dialog=page.getByRole('dialog',{name:'设置'});
   await dialog.getByRole('button',{name:'文件设置',exact:true}).click();
   const option=dialog.getByRole('switch',{name:'筛选数据是否索引'});
   assert.equal(await option.getAttribute('aria-checked'),String(expected));
   if(target!==expected)await option.click();
   await dialog.getByRole('button',{name:'保存设置',exact:true}).click();
   await dialog.waitFor({state:'hidden',timeout:90000});
  }
  await hiddenSetting(true,false);
  await waitFor(()=>!raw(next,latestPersonal,['--fast','-c','隐藏指标词',originals,'--json']).stdout.includes('隐藏指标词'));
  command(next,latestPersonal,['service','stop']);personalRunning=false;
  command(next,latestPersonal,['api','web','start','--host','127.0.0.1','--port',String(listen)]);personalRunning=true;
  await waitFor(async()=>(await fetch(entry)).ok);
  await page.reload();
  const access=page.getByLabel('网页访问码',{exact:true});
  if(await access.count()){
   await access.fill(code);await page.getByRole('button',{name:'进入知识库'}).click();
  }
  await hiddenSetting(false,true);
  await waitFor(()=>raw(next,latestPersonal,['--fast','-c','隐藏指标词',originals,'--json']).stdout.includes('隐藏指标词'));
  await page.reload();
  await hiddenSetting(true,true);
  console.log('个人网页中隐藏行默认开启，关闭和重新开启后检索随之更新');
  const enterprise=path.join(stage,'enterprise-mode');
  const pass=randomUUID();
  const tenant=command(next,latestPersonal,['enterprise','--data-dir',enterprise,'init','--login','mode-check','--tenant','验收','--password-stdin'],pass+'\n').split(' ').at(-1);
  for(const data of [enterprise,path.join(enterprise,'tenants',tenant)]){
   const before=fs.readdirSync(data).sort();
   for(const args of [['list'],['api','status'],['mcp','--stdio','--data-dir',data],['service','serve']]){
    const denied=raw(next,data,args);assert.notEqual(denied.status,0);assert(denied.stderr.includes('企业数据目录只能通过企业模式打开'),denied.stderr);
   }
   assert.deepEqual(fs.readdirSync(data).sort(),before);
  }
  const deny=raw(next,latestPersonal,['enterprise','--data-dir',latestPersonal,'serve']);assert.notEqual(deny.status,0);
  console.log('C08 个人 CLI、Web 服务命令与 stdio MCP 在写入前拒绝企业实例及租户库');
  const hash=file=>createHash('sha256').update(fs.readFileSync(file)).digest('hex');
  const report={baseline:'669b4b29d3806b3087e4a3fa9cc4833e727a8701',baseline_sha256:hash(base),
   candidate_sha256:hash(next),source:'synthetic',scoring:'local fixture',scoring_checks:scores.length,
   checks:['FTS5','SAG2 input','content','intentional personal hidden-row default change',
    'existing personal library upgrades and reindexes automatically',
    'personal browser hidden-row toggle and reindex','disabled personal setting survives restart','incremental indexing',
    'remove and restore','personal stdio MCP','personal web login','personal and enterprise isolation'],
   cleanup:'temporary instances removed'};
  if(process.env.SAG_TEST_REPORT)fs.writeFileSync(process.env.SAG_TEST_REPORT,JSON.stringify(report,null,2)+'\n');
 }finally{
  if(browser)await browser.close();
  if(personalRunning)command(next,latestPersonal,['service','stop']);
  // CLI commands may start a background service even when the test fails.
  // Stop only the two disposable instances before removing their data roots.
  for(const [exe,data] of [[base,path.join(stage,'personal-base')],[next,latestPersonal]]){
   if(fs.existsSync(data))raw(exe,data,['service','stop']);
  }
  await new Promise(resolve=>decisions.close(resolve));
  fs.rmSync(stage,{recursive:true,force:true});
 }
})().catch(error=>{console.error(error.stack);process.exitCode=1;});
