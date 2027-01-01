// Run questions through isolated workbenches. Configuration is read from stdin
// and never logged; model credentials remain in the service.
const assert=require('node:assert/strict');
const fs=require('node:fs');
const {createHash,X509Certificate}=require('node:crypto');
const {chromium}=require('playwright-core');

async function main(){
 let raw='';for await(const chunk of process.stdin)raw+=chunk;
 const input=JSON.parse(raw);
 assert(input.samples.length>=1&&input.samples.length<=5);
 assert.equal(new Set(input.samples.map(row=>row.tenant_id)).size,input.samples.length);
 assert.equal(new Set(input.samples.map(row=>row.id)).size,input.samples.length);
 if(input.require_pass){
  for(const row of input.samples){
   assert(typeof row.expected_answer==='string'&&row.expected_answer.trim().length>0,'Answerable case needs an expected answer');
   assert(row.file_id&&Number.isInteger(row.revision)&&row.revision>0&&/^[a-f0-9]{64}$/.test(row.sha256)
    &&row.citation_text,'Answerable case needs original file, revision, digest and passage');
  }
 }
 const origin=new URL(input.origin),args=['--no-sandbox','--no-proxy-server'];
 if(origin.protocol==='https:'){
  const pin=createHash('sha256').update(new X509Certificate(fs.readFileSync(input.cert))
   .publicKey.export({type:'spki',format:'der'})).digest('base64');
  args.push('--ignore-certificate-errors-spki-list='+pin);
 }else assert(origin.protocol==='http:'&&origin.hostname==='127.0.0.1','TLS required outside the local fixture');
 const browser=await chromium.launch({...(process.env.CHROMIUM_PATH ? {executablePath:process.env.CHROMIUM_PATH} : {}),
  args});
 const results=[];
 function persist(){fs.writeFileSync(input.report,JSON.stringify({candidate_sha256:input.candidate_sha256,
   workbook_sha256:input.workbook_sha256,model:input.model,model_questions:results.length,results},null,2)+'\n',{mode:0o600})}
 try{
  for(const row of input.samples){
   assert(!/\.(?:xlsx?|docx?|pdf|txt)\b/i.test(row.question));
   const page=await browser.newPage({locale:'zh-CN',viewport:{width:1280,height:900},reducedMotion:'reduce'});
   page.setDefaultTimeout(20000);
   const result={topic:row.id,village:row.village,question:row.question,source_sha256:row.sha256,ui:{}};
   try{
    await page.addInitScript(()=>{const native=window.fetch.bind(window);window.fetch=async(input,options)=>{
     const response=await native(input,options);
     if(String(input)==='/enterprise/ask'){
      const captured={started:Date.now()};window.sagAcceptanceAnswer=captured;
      response.clone().text().then(text=>{captured.raw=text;captured.done=Date.now()},
       error=>{captured.error=String(error);captured.done=Date.now()});
     }
     return response;
    };});
    await page.goto(input.origin);
    await page.getByLabel('账号',{exact:true}).fill(input.login);
    await page.getByLabel('口令',{exact:true}).fill(input.password);
    await page.getByRole('button',{name:'登录',exact:true}).click();
    await page.getByLabel('知识库',{exact:true}).selectOption(row.tenant_id);
    const library=page.getByRole('region',{name:/^(文件列表|网格视图)$/});
    await library.getByRole('heading',{name:row.village,exact:true}).waitFor();
    await page.locator('.workspace-switch').getByRole('button',{name:'问答',exact:true}).click();
    const composer=page.locator('.composer');
    await composer.getByRole('textbox').fill(row.question);
    const sent=page.waitForRequest(request=>request.url().endsWith('/enterprise/ask'));
    const received=page.waitForResponse(response=>response.url().endsWith('/enterprise/ask'));
    await composer.getByRole('button',{name:'发送问题',exact:true}).click();
    const request=await sent,body=request.postDataJSON();
    assert.equal(body.question,row.question);assert.deepEqual(body.scope,[]);assert.deepEqual(body.references,[]);
    assert.equal(body.conversation_id,null);assert.equal(request.headers()['x-sag-tenant'],row.tenant_id);
    const response=await received;result.http_status=response.status();
    await page.waitForFunction(()=>window.sagAcceptanceAnswer?.done,undefined,{timeout:290000});
    const captured=await page.evaluate(()=>window.sagAcceptanceAnswer);
    if(captured.error)throw Error(captured.error);
    const frames=captured.raw.trim().split('\n').filter(Boolean).map(line=>JSON.parse(line));
    const complete=frames.find(frame=>frame.type==='complete')?.value;
    const failure=frames.find(frame=>frame.type==='error');
    if(!complete?.turn?.answer)throw Error(failure?.value?.message||'没有完成的回答');
    result.answer=complete.turn.answer;
    result.conversation_id=complete.conversation_id;
    result.request_id=complete.request_id||response.headers()['x-request-id'];
    result.citations=complete.turn.citations||[];
    const citationIndex=result.citations.findIndex(citation=>citation.sha256===row.sha256
      && (!row.file_id||citation.file_id===row.file_id)
      && (!row.revision||citation.revision===row.revision));
    result.matched_source=citationIndex>=0;
    if(row.expected_answer!==undefined)result.matched_answer=result.answer===row.expected_answer;
    result.default_scope=true;
    result.persisted=await page.evaluate(async({id,tenant,question,answer})=>{
     const state=await(await fetch('/enterprise/session')).json();
     if(state.tenant_id!==tenant)return false;
     const headers={'X-Sag-Tenant':state.tenant_id,'X-Sag-Scope':String(state.scope_version)};
     const response=await fetch('/enterprise/chat?'+new URLSearchParams({conversation_id:id}),{headers});
     if(!response.ok)return false;
     const value=await response.json();
     const turn=value.conversation.messages.at(-1);
     return value.conversation.id===id&&turn?.question===question&&turn.answer===answer;
    },{id:complete.conversation_id,tenant:row.tenant_id,question:row.question,answer:result.answer});
    result.elapsed_ms=captured.done-captured.started;
    try{
     await page.locator('article.answer').last().waitFor();result.ui.rendered=true;
     const history=page.waitForResponse(async response=>{
      if(!response.url().endsWith('/enterprise/conversations')||!response.ok())return false;
      const conversations=await response.json();
      return conversations.some(item=>item.id===complete.conversation_id);
     });
     await page.reload();await library.waitFor();
     await page.locator('.workspace-switch').getByRole('button',{name:'问答',exact:true}).click();
     const conversations=await (await history).json();
     const saved=conversations.find(item=>item.id===complete.conversation_id);
     assert(saved?.title&&conversations.filter(item=>item.title===saved.title).length===1,'History title is ambiguous');
     await page.locator('.recent-list').getByRole('button',{name:saved.title,exact:true}).click();
     await page.locator('.user-message').filter({hasText:row.question}).waitFor();
     result.ui.reopened_conversation_id=saved.id;
     result.ui.history=true;
     const rendered=page.locator('article.answer').last();
     if(row.expected_text)await rendered.getByText(row.expected_text,{exact:false}).filter({visible:true}).first().waitFor();
     const refs=citationIndex>=0
      ? rendered.locator(`button[data-citation="${citationIndex}"],button[data-cite="${citationIndex}"]`)
      : rendered.locator('button[data-citation],button[data-cite]');
     if(await refs.count()){
      await refs.first().click();
      const citation=page.getByRole('dialog',{name:'引用原文',exact:true});
      await citation.waitFor();
      result.ui.citation_opened=true;
      if(row.citation_text){
       await citation.locator('.citation-document').getByText(row.citation_text,{exact:false}).first().waitFor();
       result.ui.citation_text_verified=true;
      }
     }else result.ui.citation_opened=false;
     if(row.file_id&&row.revision){
      result.download_sha256=await page.evaluate(async({fileId,revision})=>{
       const state=await (await fetch('/enterprise/session')).json();
       const headers={'X-Sag-Tenant':state.tenant_id,'X-Sag-Scope':String(state.scope_version)};
       const response=await fetch('/enterprise/file/download?'+new URLSearchParams({file_id:fileId,revision}),{headers});
       if(!response.ok)throw Error('original download HTTP '+response.status);
       const digest=await crypto.subtle.digest('SHA-256',await response.arrayBuffer());
       return Array.from(new Uint8Array(digest),byte=>byte.toString(16).padStart(2,'0')).join('');
      },{fileId:row.file_id,revision:String(row.revision)});
      assert.equal(result.download_sha256,row.sha256);
     }
    }catch(error){result.ui.error=error.message;}
   }catch(error){result.error=String(error.message).slice(0,400)}
   finally{await page.close()}
   results.push(result);persist();
   console.log(JSON.stringify({topic:result.topic,completed:!!result.answer,
    matched_source:!!result.matched_source,persisted:!!result.persisted,ui:result.ui,error:!!result.error}));
   // A missing answer may mean unavailable credentials; avoid repeated calls.
   if(!result.answer)break;
  }
  if(input.require_pass&&(results.length!==input.samples.length||results.some(result=>
    result.error||result.ui.error||!result.answer||!result.matched_source||!result.persisted
    ||!result.ui.history||!result.ui.citation_opened||result.matched_answer!==true
    ||(input.samples.find(row=>row.id===result.topic).citation_text&&!result.ui.citation_text_verified)))){
   process.exitCode=1;
  }
 }finally{await browser.close()}
}
main().catch(error=>{console.error('真实问答验收中断：'+error.message);process.exitCode=1});
