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
const scoredFiles = [];
let testCase = '';
let service;
let baseUrl;
const excelPaths={};
const inspectionOnly=process.argv.includes('--inspection');
let inspectionRows;
const inspectionQuestion='巡检记录里处理结果为“已办结”的共有多少条巡检？按巡检编号计数，包含隐藏行。请给出数值并引用原文。';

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
    const parts=[];
    for await(const part of request)parts.push(part);
    const value=JSON.parse(Buffer.concat(parts));
    if(value.model==='fixture-jev') {
      const answers=Object.fromEntries(Object.entries(value.questions).map(([key,q])=>{
        const match=/lunarvaultqz record (\d+)/.exec(q.instructions.candidate_passage);
        assert(match,'unexpected decision input');
        scoredFiles.push(Number(match[1]));
        return [key,{type:'noul',noul:0.55+Number(match[1])/40}];
      }));
      response.writeHead(200,{'Content-Type':'application/json'});
      response.end(JSON.stringify({answers}));
      return;
    }
    assert(request.url.includes('chat/completions'), `Unexpected endpoint: ${request.url}`);
    const system=value.messages.find(message=>message.role==='system')?.content;
    const toolMessages=value.messages.filter(message=>message.role==='tool');
    events.push({testCase,system,toolCount:toolMessages.length,tools:toolMessages.map(m=>m.content),
      definitions:value.tools,request:value});
    response.writeHead(200,{'Content-Type':'text/event-stream','Cache-Control':'no-cache'});
    const frame=(delta,finish_reason=null)=>response.write('data: '+JSON.stringify({choices:[{index:0,delta,finish_reason}]})+'\n\n');
    const inspection=testCase.endsWith('-inspection');
    if(testCase.endsWith('-paged')) {
      if(toolMessages.length < 2) {
        const offset=toolMessages.length===0?0:JSON.parse(toolMessages[0].content).next_offset;
        assert.equal(offset,toolMessages.length*20);
        frame({role:'assistant',tool_calls:[{index:0,id:'page-'+offset,type:'function',
          function:{name:'sag2_grep',arguments:JSON.stringify({query:'已办结',offset,length:20})}}]},'tool_calls');
      } else {
        const rows=toolMessages.flatMap(m=>JSON.parse(m.content).sources);
        assert.equal(rows.length,26);
        frame({role:'assistant',content:'26 条。'+rows.map(r=>r.cite_as).join('')},'stop');
      }
    } else if(inspection || testCase.endsWith('-excel')) {
      if(toolMessages.length===0)frame({role:'assistant',tool_calls:[{index:0,id:'table-read',type:'function',
        function:{name:'sag2_read',arguments:JSON.stringify({path:excelPaths[testCase],offset:0,length:inspection?15000:500})}}]},'tool_calls');
      else if(inspection) {
        // Controlled response tests the evidence and citation path, not live answer quality.
        const rows=JSON.parse(toolMessages.at(-1).content).sources;
        const refs=inspectionRows.map(({term})=>{
          const found=rows.filter(r=>r.cite_as&&r.content.includes(term)&&r.content.includes('已办结'));
          assert.equal(found.length,1,term);
          return found[0].cite_as;
        });
        assert.equal(new Set(refs).size,26);
        frame({role:'assistant',content:'26 条。'+refs.join('')},'stop');
      } else {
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

// One unique score per file makes ordering independent of insertion order.
// More than ten matches distinguishes the deep search page from the answer tool.
const rankingDocs=Array.from({length:14},(_,i)=>({
  name:'record-'+i+'.txt',body:'lunarvaultqz record '+i+'\n'
}));
async function compareSearch({web,api,headers,folder,modelUrl}) {
  const fileIds=[];
  for (const {name,body} of rankingDocs) {
    const target={folder_id:folder.folder_id,name,operation_id:randomUUID()};
    const response=await fetch(baseUrl+'/enterprise/upload?'+new URLSearchParams({target:JSON.stringify(target)}),
      {method:'POST',headers:headers(),body});
    assert.equal(response.status,200,await response.clone().text());
    fileIds.push((await response.json()).id);
  }
  await waitFor(async()=>{
    const files=(await api('workspace')).files;
    return fileIds.every(id=>files.some(item=>item.id===id&&item.indexed));
  });
  const evidence=({content,hash,heading,start_line,end_line,source_spans})=>
    ({content,hash,heading,start_line,end_line,source_spans});
  for(const query of [marker,'CellMarker42','xyznomatchqz']) {
    const direct=await web('search_quick',{id:randomUUID(),query,scope:[],page:1});
    const guarded=await api('search',{query,mode:'quick',scope:[],page:1});
    assert.deepEqual(guarded.pagination,direct.pagination);
    assert.deepEqual(guarded.terms,direct.terms);
    const passages=result=>result.hits.map(hit=>evidence(hit.candidate));
    assert.equal(direct.hits.length,query==='xyznomatchqz'?0:1);
    assert.deepEqual(passages(guarded),passages(direct));
  }
  const setJev=settings=>{
    settings.jev.url=modelUrl;
    settings.jev.model='fixture-jev';
    settings.jev.models=['fixture-jev'];
    return settings;
  };
  await web('save_settings',{settings:setJev(await web('get_settings')),answer_key:'',
    jev_key:'synthetic-only',mcp_credentials:{}});
  const settings=setJev((await api('workspace')).settings);
  await api('settings/save',{sections:['models'],revision:settings.tenant_config_revision,
    settings,jev_key:'synthetic-only'});
  const query='lunarvaultqz';
  const personal=await web('run_query',{query:{id:randomUUID(),kind:'deep_search',question:query,
    scope:[],references:[],model:'fixture-answer',conversation_id:null,replace_from:null,page:null,images:[]}});
  const deep=scope=>api('search',{query,mode:'deep',scope});
  const all=await deep([]);
  assert.equal(personal.results.length,rankingDocs.length);
  const ranked=c=>({...evidence(c),score:c.score});
  assert.equal(all.hits.length,personal.results.length);
  assert.deepEqual(all.hits.map(h=>ranked(h.candidate)),personal.results.map(ranked));
  assert.deepEqual(all.hits.map(h=>h.file_id),[...fileIds].reverse());
  scoredFiles.length=0;
  const one=await deep([fileIds[0]]);
  assert.deepEqual([...new Set(scoredFiles)],[0],'only the selected file may reach the scorer');
  assert.deepEqual(one.hits.map(h=>h.file_id),[fileIds[0]]);
  assert.deepEqual(ranked(one.hits[0].candidate),ranked(personal.results.at(-1)));
  return {quick_cases:3,ranked_files:all.hits.length,single_file_hits:one.hits.length,scoped_files_scored:new Set(scoredFiles).size};
}

async function jsonRequest(url, headers, body) {
  const response=await fetch(url,{method:body===undefined?'GET':'POST',headers:{...headers,
    ...(body===undefined?{}:{'Content-Type':'application/json'})},body:body===undefined?undefined:JSON.stringify(body)});
  const text=await response.text();
  assert.equal(response.status,200,`${response.status} ${text}`);
  return text?JSON.parse(text):null;
}

(async()=>{
  fs.mkdirSync(documents,{recursive:true});
  const inspectionName='巡检登记.xlsx';
  const workbook=path.join(documents,inspectionName);
  const excel=path.join(documents,'表格样本.xlsx');
  if(inspectionOnly) {
    inspectionRows=JSON.parse(execFileSync('python3',['-c',`
import json, runpy, sys
from pathlib import Path
make=runpy.run_path(sys.argv[1])['workbook_fixture']
data, rows=make('HiddenD4AcceptanceMarker')
Path(sys.argv[2]).write_bytes(data)
print(json.dumps(rows))
`,path.join(__dirname,'enterprise-hidden-rows-e2e.py'),workbook],{encoding:'utf8'}));
    assert.equal(inspectionRows.length,26);
    assert.equal(inspectionRows.filter(row=>row.hidden).length,14);
  } else {
    fs.writeFileSync(path.join(documents,'验收样本.md'),source);
    for (const {name,body} of rankingDocs) fs.writeFileSync(path.join(documents,name),body);
    execFileSync('python3',['-c',
      'from openpyxl import Workbook; import sys; w=Workbook(); s=w.active; s.append(["项目","状态"]); s.append(["CellMarker42","已完成"]); s.append(["其他","处理中"]); w.save(sys.argv[1])',excel]);
  }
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
    const uploadDocument=async(name,body)=>{
      const target={folder_id:folder.folder_id,name,operation_id:randomUUID()};
      const response=await fetch(baseUrl+'/enterprise/upload?'+new URLSearchParams({target:JSON.stringify(target)}),
        {method:'POST',headers:headers(),body});
      assert.equal(response.status,200,await response.clone().text());
      const file=await response.json();
      await waitFor(async()=> (await api('workspace')).files.some(item=>item.id===file.id&&item.indexed));
      return file;
    };
    let file,excelFile,inspectionFile;
    if(inspectionOnly) {
      inspectionFile=await uploadDocument(inspectionName,fs.readFileSync(workbook));
      excelPaths['personal-inspection']=workbook;
      excelPaths['enterprise-inspection']=inspectionFile.id;
    } else {
      file=await uploadDocument('验收样本.md',source);
      excelFile=await uploadDocument('表格样本.xlsx',fs.readFileSync(excel));
      excelPaths['personal-excel']=excel;
      excelPaths['enterprise-excel']=excelFile.id;
    }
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
    const first=label=>events.find(event=>event.testCase===label&&event.toolCount===0);
    let search,workbookHash,bookRefs;
    if(inspectionOnly) {
      const personalBook=await personalAsk('personal-inspection',inspectionQuestion);
      const enterpriseBook=await enterpriseAsk('enterprise-inspection',inspectionQuestion);
      const answer=(personalBook.turn??personalBook.conversation.messages.at(-1)).answer;
      assert.equal(enterpriseBook.turn.answer,answer);
      assert.equal(new Set(answer.match(/\[\d+\]/g)).size,26);
      workbookHash=createHash('sha256').update(fs.readFileSync(workbook)).digest('hex');
      bookRefs=enterpriseBook.turn.citations;
      assert.equal(bookRefs.filter(c=>c.table_row).length,26);
      assert(bookRefs.every(c=>c.file_id===inspectionFile.id&&c.revision===inspectionFile.revision&&c.sha256===workbookHash));

      // Compare paginated hits separately from reading the whole workbook.
      const direct=(await personalAsk('personal-paged',inspectionQuestion)).conversation.messages.at(-1);
      const scoped=(await enterpriseAsk('enterprise-paged',inspectionQuestion)).turn;
      assert.equal(scoped.answer,direct.answer);
      assert.equal(new Set(scoped.answer.match(/\[\d+\]/g)).size,26);
      assert.deepEqual(scoped.citations.map(row=>row.content),direct.evidence.map(row=>row.content));
      assert.equal(scoped.citations.length,26);
      assert(scoped.citations.every((c,i)=>c.table_row&&c.content.includes(inspectionRows[i].term)&&
        c.file_id===inspectionFile.id&&c.revision===inspectionFile.revision&&c.sha256===workbookHash));
      const guidance=JSON.parse(events.find(e=>e.testCase==='personal-inspection'&&e.toolCount===1).tools[0]).table_citation_instruction;
      assert(guidance?.includes('cite_as'));
      const p=events.filter(e=>e.testCase==='personal-paged');
      const e=events.filter(e=>e.testCase==='enterprise-paged');
      assert.equal(p.length,3);
      assert.equal(e.length,p.length);
      for(const [i,event] of p.entries()) {
        const expected=structuredClone(event.request);
        assert.deepEqual(event.definitions,first('personal-inspection').definitions);
        assert.deepEqual(e[i].definitions,first('enterprise-inspection').definitions);
        expected.tools=e[i].definitions;
        for(const [j,message] of expected.messages.entries()) {
          if(message.role!=='tool') continue;
          const actual=e[i].request.messages[j].content;
          const body=JSON.parse(message.content);
          assert.equal(body.table_citation_instruction,guidance);
          for(const entry of [...body.sources,...body.matches]) {
            assert.equal(path.basename(entry.path),inspectionName+'.md');
            entry.path=inspectionFile.id;
          }
          for(const source of body.sources) {
            assert.equal(source.title,inspectionName+'.md');
            source.title=inspectionName;
            assert.equal(source.worksheet_row,null);
            assert(!('spans' in source));
          }
          for(const match of body.matches) {
            assert(!('line' in match));
            match.name=inspectionName;
          }
          assert.deepEqual(JSON.parse(actual),body);
          message.content=actual;
        }
        assert.deepEqual(e[i].request,expected);
      }
    } else {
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
      search=await compareSearch({web,api,headers,folder,modelUrl});
    }
    // Compare exactly what the model sees. Paths become managed IDs, and a
    // converted workbook is identified by its original name instead of its cache name.
    for (const label of inspectionOnly?['inspection']:['default','custom','excel']) {
      const p=events.filter(e=>e.testCase==='personal-'+label);
      const e=events.filter(e=>e.testCase==='enterprise-'+label);
      assert.equal(e.length,p.length);
      for (const [i,event] of p.entries()) {
        const expected=structuredClone(event.definitions);
        for (const {function:fn} of expected) {
          if (fn.parameters.properties.path) fn.parameters.properties.path.description=fn.name==='sag2_read'
            ?'本轮授权文件 ID。不能使用目录或租户 ID。已知可直接使用，否则按需从 list、grep 或 search 返回的 path 定位。'
            :'当前选择的目录范围已自动生效，查询该范围时省略 path。只能用已确认的文件 ID 进一步缩小范围，不能传目录或租户 ID。';
        }
        assert.deepEqual(e[i].definitions,expected);
        assert.equal(e[i].system,event.system);
      }
      const inspection=label==='inspection';
      const isExcel=inspection||label==='excel';
      const name=inspection?inspectionName:isExcel?'表格样本.xlsx':'验收样本.md';
      const id=inspection?inspectionFile.id:isExcel?excelFile.id:file.id;
      if (!isExcel) {
        const failure=JSON.parse(e.at(-1).tools[0]);
        assert.equal(failure.isError,true);
        assert.deepEqual(failure.content,[{type:'text',text:'当前范围内无法完成本次工具调用。'}]);
        assert.equal(JSON.parse(p.at(-1).tools[0]).isError,true);
      }
      const original=JSON.parse(p.at(-1).tools.at(-1));
      const scoped=JSON.parse(e.at(-1).tools.at(-1));
      if (isExcel) {
        assert(original.table_citation_instruction);
        assert(original.worksheet_location);
        assert(original.sources.length && original.sources.every(s=>s.worksheet_row===null && !('spans' in s)));
      } else {
        assert(!original.worksheet_location);
        assert(!original.table_citation_instruction);
        assert(original.sources.every(s=>s.spans.length));
        assert(original.matches.every(m=>m.line>0));
      }
      const normalizePath=entry=>{
        assert.equal(path.basename(entry.path),isExcel?name+'.md':name);
        entry.path=id;
      };
      for(const source of original.sources) {
        normalizePath(source);
        assert.equal(source.title,isExcel?name+'.md':name);
        source.title=name;
      }
      for(const entry of isExcel?[original]:original.matches) {
        normalizePath(entry);
        entry.name=name;
      }
      assert.deepEqual(scoped,original);
      if(inspection) {
        assert.equal(p.length,2);
        assert(bookRefs.every(c=>c.indexed_sha256===original.version));
        for(const [i,event] of p.entries()) {
          // Check the entire request. Tool definitions and returned sources were verified above.
          const expected=structuredClone(event.request);
          expected.tools=e[i].definitions;
          for(const message of expected.messages) {
            if(message.role==='tool') {
              assert.deepEqual(JSON.parse(message.content),JSON.parse(event.tools[0]));
              message.content=e[i].tools[0];
            }
            for(const call of message.tool_calls??[]) {
              assert.equal(call.function.name,'sag2_read');
              const args=JSON.parse(call.function.arguments);
              assert.equal(args.path,workbook);
              call.function.arguments=JSON.stringify({...args,path:id});
            }
          }
          assert.deepEqual(e[i].request,expected);
        }
      }
    }
    if(process.env.SAG_TEST_REPORT) {
      const hash=value=>createHash('sha256').update(value).digest('hex');
      const report={baseline:process.env.SAG_BASELINE_BINARY ? 'explicit binary' : '669b4b29d3806b3087e4a3fa9cc4833e727a8701',
        baseline_binary_sha256:hash(fs.readFileSync(baseline)),candidate_binary_sha256:hash(fs.readFileSync(candidate)),
        model:'local fixture',jev:'disabled for answers, local fixture for deep search',source:'synthetic',search,
        inspection:inspectionOnly?{original_sha256:workbookHash,indexed_sha256:bookRefs[0].indexed_sha256,
          rows:inspectionRows.length,hidden:inspectionRows.filter(r=>r.hidden).length,
          controlled_inline_citations:26,grep_pages:[20,6],full_requests_match_after_identity_mapping:true}:undefined,
        table_tool_result_matches_personal:true,
        tool_definitions_match_except_file_id:true,table_citation_instruction_matches_personal:true,
        cases:inspectionOnly?undefined:Object.fromEntries(['personal-default','enterprise-default','personal-custom','enterprise-custom'].map(label=>
          [label,{system_sha256:hash(first(label).system),model_calls:events.filter(event=>event.testCase===label).length,
            search_error_then_grep_with_citation:true}]))};
      fs.writeFileSync(process.env.SAG_TEST_REPORT,JSON.stringify(report,null,2)+'\n');
    }
    if(inspectionOnly){console.log('PASS 26 indexed rows, 14 hidden, read and paged grep requests, 26 controlled inline citations');return;}
    console.log('PASS',search);
    console.log('PASS: 默认和自定义系统提示、工具说明、原文、版本与引用规则对齐个人版。文件 ID 和脱敏错误单独核对。');
  } finally {
    if(service?.exitCode===null){service.kill('SIGTERM');await once(service,'close').catch(()=>{});}
    try{cli(baseline,personal,['service','stop']);}catch{}
    await new Promise(resolve=>model.close(resolve));
    fs.rmSync(temporary,{recursive:true,force:true});
  }
})().catch(error=>{console.error(error.stack);process.exitCode=1});
