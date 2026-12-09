// Compare an explicitly selected converted file against the frozen personal
// baseline. The document, model and application instances are disposable.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const {execFileSync} = require('node:child_process');
const {createHash,randomUUID} = require('node:crypto');
const {createServer} = require('node:http');
const {once} = require('node:events');

const baseline=path.resolve(process.env.SAG_BASELINE_BINARY);
const candidate=path.resolve(process.env.SAG_TEST_BINARY);
const stage=fs.mkdtempSync(path.join(os.tmpdir(),'sag-converted-ignore-parity-'));
const marker='SyntheticConvertedMarker673';
const observations=[];
let outputPath='',label='';
const model=createServer(async(request,response)=>{
 try{
  assert(request.url.includes('chat/completions'));
  const chunks=[];for await(const chunk of request)chunks.push(chunk);
  const payload=JSON.parse(Buffer.concat(chunks));
  const tools=payload.messages.filter(message=>message.role==='tool');
  response.writeHead(200,{'Content-Type':'text/event-stream','Cache-Control':'no-cache'});
  const frame=(delta,finish_reason=null)=>response.write('data: '+JSON.stringify({choices:[{index:0,delta,finish_reason}]})+'\n\n');
  if(!tools.length)frame({role:'assistant',tool_calls:[{index:0,id:'selected-grep',type:'function',
   function:{name:'sag2_grep',arguments:JSON.stringify({query:marker,path:outputPath,length:15})}}]},'tool_calls');
  else{
   const payloads=tools.map(message=>JSON.parse(String(message.content)));
   observations.push({label,found:payloads.some(content=>(content.matches??[]).length>0),
    errors:payloads.filter(content=>content.isError).map(content=>content.content)});
   frame({role:'assistant',content:'合成验证完成。'},'stop');
  }
  response.end('data: [DONE]\n\n');
 }catch(error){if(!response.headersSent)response.writeHead(500);response.end();}
});

async function port(){const server=createServer();server.listen(0,'127.0.0.1');await once(server,'listening');
 const result=server.address().port;await new Promise(resolve=>server.close(resolve));return result}
async function wait(fn,timeout=30000){const end=Date.now()+timeout;let last;while(Date.now()<end){
 try{last=await fn();if(last)return last}catch(error){last=error.message}await new Promise(resolve=>setTimeout(resolve,100))}
 throw Error('Timeout: '+String(last))}
async function run(binary,index){
 const root=path.join(stage,String(index)),data=path.join(root,'data'),docs=path.join(root,'docs');
 fs.mkdirSync(docs,{recursive:true});
 execFileSync('python3',['-c',`import importlib.util,sys
spec=importlib.util.spec_from_file_location('fixture',sys.argv[1]); module=importlib.util.module_from_spec(spec); spec.loader.exec_module(module)
open(sys.argv[2],'wb').write(module.docx(sys.argv[3]))`,
 path.resolve('tests/enterprise-program-e2e.py'),path.join(docs,'fixture.docx'),marker]);
 const env={...process.env,SAG_DATA_DIR:data,SAG_DESKTOP_DATA_DIR:data,XDG_CONFIG_HOME:path.join(root,'config')};
 const cli=args=>execFileSync(binary,args,{encoding:'utf8',stdio:['pipe','pipe','pipe'],env,timeout:90000}).trim();
 const base='http://127.0.0.1:'+await port();
 try{
  cli(['add',docs,'--timeout','60']);
  cli(['api','web','start','--host','127.0.0.1','--port',new URL(base).port]);
  cli(['api','web','access-code','on']);
  const headers={Authorization:'Bearer '+cli(['api','web','code']),Origin:base,'X-Sag-Tab':randomUUID()};
  await wait(()=>fetch(base).then(response=>response.ok));
  async function web(operation,args){
   const response=await fetch(base+'/web/operation',{method:'POST',headers:{...headers,'Content-Type':'application/json'},
    body:JSON.stringify({operation,...(args?{args}:{})})});
   const body=await response.text();assert.equal(response.status,200,body);return body?JSON.parse(body):null;
  }
  const session=await fetch(base+'/web/session',{headers});assert.equal(session.status,200);
  const settings=await web('get_settings');
  settings.answer.url=`http://127.0.0.1:${model.address().port}/v1`;
  settings.answer.model='fixture-answer';settings.answer.models=['fixture-answer'];settings.watch=false;
  settings.conversion_storage={mode:'library'};
  await web('save_settings',{settings,answer_key:'synthetic-only',jev_key:'',mcp_credentials:{}});
  outputPath=execFileSync('python3',['-c',`import sqlite3,sys
with sqlite3.connect(sys.argv[1]) as db:
 row=db.execute('SELECT output FROM conversions WHERE source=? AND valid=1',(sys.argv[2],)).fetchone()
 assert row,row
 print(row[0])`,path.join(data,'sag.sqlite'),path.join(docs,'fixture.docx')],{encoding:'utf8'}).trim();
  assert(outputPath.startsWith(docs+path.sep),outputPath);
  assert(fs.existsSync(outputPath));assert(fs.readFileSync(outputPath,'utf8').includes(marker));
  for(const [scenario,rule] of [['none',''],['source','fixture.docx\n'],['output','.sag-converted/\n']]){
   fs.writeFileSync(path.join(docs,'.sagignore'),rule);
   label=(index===0?'baseline':'candidate')+'-'+scenario;
   await web('run_query',{query:{id:randomUUID(),kind:'ask',question:'请查找合成标记。',scope:[],references:[],
    model:'fixture-answer',conversation_id:null,replace_from:null,page:null,images:[]}});
   assert(observations.some(item=>item.label===label),'模拟模型未收到工具结果: '+label);
  }
 }finally{try{cli(['service','stop'])}catch{}}
}
(async()=>{
 model.listen(0,'127.0.0.1');await once(model,'listening');
 try{
  await run(baseline,0);await run(candidate,1);
  const cases=Object.fromEntries(['none','source','output'].map(scenario=>{
   const personal=observations.filter(item=>item.label==='baseline-'+scenario).at(-1);
   const enterpriseCandidate=observations.filter(item=>item.label==='candidate-'+scenario).at(-1);
   assert(personal&&enterpriseCandidate,scenario);
   assert.deepEqual(enterpriseCandidate.errors,personal.errors,JSON.stringify({scenario,personal,enterpriseCandidate}));
   assert.equal(enterpriseCandidate.found,personal.found,JSON.stringify({scenario,personal,enterpriseCandidate}));
   return [scenario,{baseline:personal.found,candidate:enterpriseCandidate.found}];
  }));
  if(process.env.SAG_TEST_REPORT){
   const digest=file=>createHash('sha256').update(fs.readFileSync(file)).digest('hex');
   fs.writeFileSync(process.env.SAG_TEST_REPORT,JSON.stringify({baseline_sha256:digest(baseline),
    candidate_sha256:digest(candidate),source:'synthetic',model:'local fixture',cases},null,2)+'\n');
  }
  console.log('PASS: 个人版转换稿显式范围的忽略规则与固定基线一致。');
 }finally{await new Promise(resolve=>model.close(resolve));fs.rmSync(stage,{recursive:true,force:true});}
})().catch(error=>{console.error(error.stack);process.exitCode=1});
