// Compare the actual personal and enterprise model requests using synthetic
// documents and a local model. No external model or user data is required.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const {createHash,randomUUID} = require('node:crypto');
const {execFileSync, spawn} = require('node:child_process');
const {createServer} = require('node:http');
const {once} = require('node:events');

const root = path.resolve(__dirname, '..');
const candidate = process.env.SAG_TEST_BINARY || path.join(root, 'cli/target/debug/sag');
const baseline = process.env.SAG_BASELINE_BINARY || path.join(root, 'qa/enterprise-acceptance/v15-personal-baseline/sag');
const temporary = fs.mkdtempSync(path.join(os.tmpdir(), 'sag-prompt-parity-'));
const personal = path.join(temporary, 'personal');
const enterprise = path.join(temporary, 'enterprise');
const documents = path.join(temporary, 'documents');
const password = randomUUID();
const marker = 'ParityBeacon97';
const source = `# 验收样本\n\n${marker} 的数值是 97。\n`;
const events = [];
let testCase = '';
let service;
let baseUrl;
const excelPaths={};

const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
async function freePort() {
  const server = createServer();
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const port = server.address().port;
  await new Promise(resolve => server.close(resolve));
  return port;
}
async function waitFor(fn, timeout=30000) {
  const until = Date.now()+timeout;
  let last;
  while (Date.now()<until) {
    try { last=await fn(); if(last)return last; } catch(error) { last=error.message; }
    await sleep(100);
  }
  throw new Error('Timeout: '+String(last));
}
function cli(binary, data, args, stdin) {
  return execFileSync(binary,args,{encoding:'utf8',input:stdin,timeout:90000,
    stdio:['pipe','pipe','pipe'],env:{...process.env,SAG_DATA_DIR:data,SAG_DESKTOP_DATA_DIR:data,
      XDG_CONFIG_HOME:path.join(temporary,'config'),APPDATA:path.join(temporary,'config')}}).trim();
}
const business = (args,stdin) => cli(candidate,enterprise,['enterprise','--data-dir',enterprise,...args],stdin);

// The fixture deliberately tries search first, then grep after the expected
// no-Jev error. Both products must still return the same source-backed answer.
const model = createServer(async (request,response) => {
  try {
    assert(request.url.includes('chat/completions'), `Unexpected endpoint: ${request.url}`);
    const parts=[];
    for await(const part of request)parts.push(part);
    const value=JSON.parse(Buffer.concat(parts));
    const system=value.messages.find(message=>message.role==='system')?.content;
    const toolMessages=value.messages.filter(message=>message.role==='tool');
    events.push({testCase,system,toolCount:toolMessages.length,tools:toolMessages.map(m=>m.content),
      grepDescription:value.tools?.find(tool=>tool.function?.name==='sag2_grep')?.function.description});
    response.writeHead(200,{'Content-Type':'text/event-stream','Cache-Control':'no-cache'});
    const frame=(delta,finish_reason=null)=>response.write('data: '+JSON.stringify({choices:[{index:0,delta,finish_reason}]})+'\n\n');
    if(testCase.endsWith('-excel')) {
      if(toolMessages.length===0)frame({role:'assistant',tool_calls:[{index:0,id:'table-read',type:'function',
        function:{name:'sag2_read',arguments:JSON.stringify({path:excelPaths[testCase],offset:0,length:500})}}]},'tool_calls');
      else {
        const source=JSON.parse(toolMessages.at(-1).content).sources.find(row=>row.content.includes('CellMarker42')&&row.cite_as);
        assert(source,'missing table evidence');
        frame({role:'assistant',content:`已找到对应记录。${source.cite_as}`},'stop');
      }
    } else if(toolMessages.length<2) {
      const search=toolMessages.length===0;
      frame({role:'assistant',tool_calls:[{index:0,id:search?'search-call':'grep-call',type:'function',
        function:{name:search?'sag2_search':'sag2_grep',arguments:JSON.stringify(search?{query:marker}:{query:marker,length:15})}}]},'tool_calls');
    } else {
      assert(toolMessages.some(message=>String(message.content).includes(marker)), 'missing source evidence');
      frame({role:'assistant',content:`${marker} 的数值是 97。[1]`},'stop');
    }
    response.end('data: [DONE]\n\n');
  } catch(error) {
    events.push({testCase,error:error.message});
    if(!response.headersSent)response.writeHead(500);
    response.end();
  }
});

async function jsonRequest(url, headers, body) {
  const response=await fetch(url,{method:body===undefined?'GET':'POST',headers:{...headers,
    ...(body===undefined?{}:{'Content-Type':'application/json'})},body:body===undefined?undefined:JSON.stringify(body)});
  const text=await response.text();
  assert.equal(response.status,200,`${response.status} ${text}`);
  return text?JSON.parse(text):null;
}

(async()=>{
  fs.mkdirSync(documents,{recursive:true});
  fs.writeFileSync(path.join(documents,'验收样本.md'),source);
  const excel=path.join(documents,'表格样本.xlsx');
  execFileSync('python3',['-c',
    'from openpyxl import Workbook; import sys; w=Workbook(); s=w.active; s.append(["项目","状态"]); s.append(["CellMarker42","已完成"]); s.append(["其他","处理中"]); w.save(sys.argv[1])',excel]);
  model.listen(0,'127.0.0.1');
  await once(model,'listening');
  const modelUrl=`http://127.0.0.1:${model.address().port}/v1`;
  const personalPort=await freePort(), enterprisePort=await freePort();
  const personalUrl=`http://127.0.0.1:${personalPort}`;
  baseUrl=`http://127.0.0.1:${enterprisePort}`;
  try {
    cli(baseline,personal,['add',documents,'--timeout','60']);
    cli(baseline,personal,['api','web','start','--host','127.0.0.1','--port',String(personalPort)]);
    cli(baseline,personal,['api','web','access-code','on']);
    const code=cli(baseline,personal,['api','web','code']);
    const webHeaders={Authorization:`Bearer ${code}`,Origin:personalUrl,'X-Sag-Tab':randomUUID()};
    await waitFor(async()=>await fetch(personalUrl).then(r=>r.ok));
    await jsonRequest(personalUrl+'/web/session',webHeaders);
    const web=(operation,args)=>jsonRequest(personalUrl+'/web/operation',webHeaders,{operation,...(args?{args}:{})});
    let settings=await web('get_settings');
    settings.answer.url=modelUrl;
    settings.answer.model='fixture-answer';
    settings.answer.models=['fixture-answer'];
    await web('save_settings',{settings,answer_key:'synthetic-only',jev_key:'',mcp_credentials:{}});

    const tenant=business(['init','--login','owner','--tenant','测试租户','--password-stdin'],password+'\n').split(' ').at(-1);
    business(['configure-model','--tenant-id',tenant,'--kind','answer','--url',modelUrl,
      '--model','fixture-answer','--key-stdin'],'synthetic-only\n');
    const log=fs.openSync(path.join(temporary,'enterprise.log'),'w',0o600);
    service=spawn(candidate,['enterprise','--data-dir',enterprise,'serve','--port',String(enterprisePort)],{stdio:['ignore',log,log]});
    fs.closeSync(log);
    await waitFor(async()=>await fetch(baseUrl).then(r=>r.ok));
    const login=await fetch(baseUrl+'/enterprise/login',{method:'POST',headers:{Origin:baseUrl,'Content-Type':'application/json'},
      body:JSON.stringify({login:'owner',password})});
    assert.equal(login.status,200);
    let state=await login.json();
    const cookie=login.headers.get('set-cookie').split(';')[0];
    const headers=(scoped=true)=>({Cookie:cookie,Origin:baseUrl,...(scoped?{'X-Sag-Tenant':state.tenant_id,
      'X-Sag-Scope':String(state.scope_version)}:{})});
    state=await jsonRequest(baseUrl+'/enterprise/switch',headers(false),{tenant_id:tenant,scope_version:state.scope_version});
    const api=(route,body)=>jsonRequest(baseUrl+'/enterprise/'+route,headers(),body);
    const folder=await api('folder/create',{name:'测试资料',parent_id:null,operation_id:randomUUID()});
    const target={folder_id:folder.folder_id,name:'验收样本.md',operation_id:randomUUID()};
    const upload=await fetch(baseUrl+'/enterprise/upload?'+new URLSearchParams({target:JSON.stringify(target)}),
      {method:'POST',headers:headers(),body:source});
    assert.equal(upload.status,200,await upload.clone().text());
    const file=await upload.json();
    await waitFor(async()=> (await api('workspace')).files.some(item=>item.id===file.id&&item.indexed));
    const excelTarget={folder_id:folder.folder_id,name:'表格样本.xlsx',operation_id:randomUUID()};
    const excelUpload=await fetch(baseUrl+'/enterprise/upload?'+new URLSearchParams({target:JSON.stringify(excelTarget)}),
      {method:'POST',headers:headers(),body:fs.readFileSync(excel)});
    assert.equal(excelUpload.status,200,await excelUpload.clone().text());
    const excelFile=await excelUpload.json();
    await waitFor(async()=> (await api('workspace')).files.some(item=>item.id===excelFile.id&&item.indexed));
    excelPaths['personal-excel']=excel;
    excelPaths['enterprise-excel']=excelFile.id;

    const question=`${marker} 的数值是什么？`;
    async function personalAsk(label,query=question) {
      testCase=label;
      return web('run_query',{query:{id:randomUUID(),kind:'ask',question:query,scope:[],references:[],model:'fixture-answer',
        conversation_id:null,replace_from:null,page:null,images:[]}});
    }
    async function enterpriseAsk(label,query=question) {
      testCase=label;
      const response=await fetch(baseUrl+'/enterprise/ask',{method:'POST',headers:{...headers(),'Content-Type':'application/json'},
        body:JSON.stringify({question:query})});
      assert.equal(response.status,200,await response.clone().text());
      const lines=(await response.text()).split('\n').filter(Boolean).map(line=>JSON.parse(line));
      const failure=lines.find(line=>line.type==='error');
      assert(!failure,JSON.stringify(failure));
      const completed=lines.find(line=>line.type==='complete');
      assert(completed,JSON.stringify(lines));
      return completed.value;
    }
    const checkAnswer=(result,mode)=>{
      const turn=result.turn??result.conversation?.messages?.at(-1);
      assert.equal(turn?.answer,`${marker} 的数值是 97。[1]`,JSON.stringify(result));
      if(mode==='enterprise')assert(turn.citations.some(citation=>citation.file_id===file.id));
      else assert(result.results.some(item=>item.path.endsWith('验收样本.md')));
    };
    checkAnswer(await personalAsk('personal-default'),'personal');
    checkAnswer(await enterpriseAsk('enterprise-default'),'enterprise');

    const custom='这是验收用的自定义系统指令，回答要简洁。';
    settings=await web('get_settings');
    settings.model_profiles['fixture-answer']={system_prompt:custom,reasoning_effort:null,sag2_enabled:true,mcp_servers:[],mcp_tools:{}};
    await web('save_settings',{settings,answer_key:'',jev_key:'',mcp_credentials:{}});
    const workspace=await api('workspace');
    workspace.settings.model_profiles['fixture-answer']={system_prompt:custom,reasoning_effort:null,sag2_enabled:true,mcp_servers:[],mcp_tools:{}};
    await api('settings/save',{sections:['answer'],revision:workspace.settings.tenant_config_revision,settings:workspace.settings});
    checkAnswer(await personalAsk('personal-custom'),'personal');
    checkAnswer(await enterpriseAsk('enterprise-custom'),'enterprise');

    const first=label=>events.find(event=>event.testCase===label&&event.toolCount===0);
    for(const label of ['personal-default','enterprise-default','personal-custom','enterprise-custom']) {
      const calls=events.filter(event=>event.testCase===label);
      assert(calls.length>=3,`${label} did not fall back from search to grep`);
      assert(!calls.some(event=>event.error),JSON.stringify(calls));
      assert(calls.some(event=>event.tools?.some(content=>String(content).includes(marker))),`${label} did not provide evidence`);
    }
    assert.equal(first('personal-default').system,first('enterprise-default').system);
    assert.equal(first('personal-custom').system,first('enterprise-custom').system);
    assert(first('personal-default').system.startsWith('你是知识库助手。'));
    assert(first('enterprise-custom').system.startsWith(custom));
    const tableQuestion='包含 CellMarker42 的记录是什么？';
    const personalTable=await personalAsk('personal-excel',tableQuestion);
    const enterpriseTable=await enterpriseAsk('enterprise-excel',tableQuestion);
    assert.match((personalTable.turn??personalTable.conversation?.messages?.at(-1))?.answer,/^已找到对应记录。\[\d+\]$/);
    assert.match((enterpriseTable.turn??enterpriseTable.conversation?.messages?.at(-1))?.answer,/^已找到对应记录。\[\d+\]$/);
    const toolResult=label=>JSON.parse(events.find(event=>event.testCase===label&&event.toolCount===1).tools[0]);
    const personalResult=toolResult('personal-excel'),enterpriseResult=toolResult('enterprise-excel');
    assert(!Object.hasOwn(personalResult,'table_counts')&&!Object.hasOwn(enterpriseResult,'table_counts'));
    assert.match(first('enterprise-excel').grepDescription,/不能据此推算工作表原件的行号/);
    assert.match(first('enterprise-excel').grepDescription,/给参与结论的每条表格记录提供可点击引用/);
    for (const instruction of [first('enterprise-excel').grepDescription, enterpriseResult.table_citation_instruction]) {
      assert.match(instruction,/只引用直接支撑回答的资料/);
      assert.match(instruction,/排除表头、分隔线和同一记录的重复片段/);
      assert.match(instruction,/引用编号、片段数量和索引行号都不能当作记录数/);
      assert.match(instruction,/不附加与问题无关的统计/);
    }
    assert.equal(enterpriseResult.source_positions?.basis,'indexed_text');
    assert.match(enterpriseResult.source_positions.explanation,/记录标识和原文引用/);
    assert(enterpriseResult.table_citation_instruction.startsWith(personalResult.table_citation_instruction+' '));
    assert.match(enterpriseResult.table_citation_instruction,/\[2\]\[3\]\[4\]/);
    const clean=value=>Array.isArray(value)?value.map(clean):value&&typeof value==='object'
      ?Object.fromEntries(Object.entries(value).filter(([key])=>!['path','name','title','version','source_positions','table_citation_instruction'].includes(key)).map(([key,item])=>[key,clean(item)])):value;
    assert.deepEqual(clean(enterpriseResult),clean(personalResult));
    if(process.env.SAG_TEST_REPORT) {
      const hash=value=>createHash('sha256').update(value).digest('hex');
      const report={baseline:process.env.SAG_BASELINE_BINARY ? 'explicit binary' : '669b4b29d3806b3087e4a3fa9cc4833e727a8701',
        baseline_binary_sha256:hash(fs.readFileSync(baseline)),candidate_binary_sha256:hash(fs.readFileSync(candidate)),
        model:'local fixture',jev:'not configured',source:'synthetic',
        table_tool_result_matches_personal:true,
        enterprise_table_total_citation_guidance:true,
        cases:Object.fromEntries(['personal-default','enterprise-default','personal-custom','enterprise-custom'].map(label=>
          [label,{system_sha256:hash(first(label).system),model_calls:events.filter(event=>event.testCase===label).length,
            search_error_then_grep_with_citation:true}]))};
      fs.writeFileSync(process.env.SAG_TEST_REPORT,JSON.stringify(report,null,2)+'\n');
    }
    console.log('PASS: 默认和自定义提示、Excel 表格数据与个人基线一致。企业版提供逐条汇总引用说明，无 Jev 时可回退并引用合成原文。');
  } finally {
    if(service?.exitCode===null){service.kill('SIGTERM');await once(service,'close').catch(()=>{});}
    try{cli(baseline,personal,['service','stop']);}catch{}
    await new Promise(resolve=>model.close(resolve));
    fs.rmSync(temporary,{recursive:true,force:true});
  }
})().catch(error=>{console.error(error.stack);process.exitCode=1});
