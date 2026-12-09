// Five real-model questions, one per isolated village. Configuration is read
// from stdin and never logged; model credentials remain in the service only.
const assert=require('node:assert/strict');
const fs=require('node:fs');
const {createHash,X509Certificate}=require('node:crypto');
const {chromium}=require('playwright-core');

async function main(){
 let raw='';for await(const chunk of process.stdin)raw+=chunk;
 const input=JSON.parse(raw);
 assert(input.samples.length>=1&&input.samples.length<=5);
 assert.equal(new Set(input.samples.map(row=>row.tenant_id)).size,input.samples.length);
 const pin=createHash('sha256').update(new X509Certificate(fs.readFileSync(input.cert))
  .publicKey.export({type:'spki',format:'der'})).digest('base64');
 const browser=await chromium.launch({...(process.env.CHROMIUM_PATH ? {executablePath:process.env.CHROMIUM_PATH} : {}),
  args:['--no-sandbox','--no-proxy-server','--ignore-certificate-errors-spki-list='+pin]});
 const results=[];
 function persist(){fs.writeFileSync(input.report,JSON.stringify({candidate_sha256:input.candidate_sha256,
   workbook_sha256:input.workbook_sha256,model_questions:results.length,results},null,2)+'\n',{mode:0o600})}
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
    const library=page.getByRole('region',{name:'文件列表'});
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
    result.citations=complete.turn.citations||[];
    result.matched_source=result.citations.some(citation=>citation.sha256===row.sha256);
    result.default_scope=true;
    result.persisted=await page.evaluate(async({id,tenant,answer})=>{
     const state=await(await fetch('/enterprise/session')).json();
     if(state.tenant_id!==tenant)return false;
     const headers={'X-Sag-Tenant':state.tenant_id,'X-Sag-Scope':String(state.scope_version)};
     const response=await fetch('/enterprise/chat?'+new URLSearchParams({conversation_id:id}),{headers});
     if(!response.ok)return false;
     const value=await response.json();return value.conversation.messages.at(-1).answer===answer;
    },{id:complete.conversation_id,tenant:row.tenant_id,answer:result.answer});
    result.elapsed_ms=captured.done-captured.started;
    try{
     await page.locator('article.answer').last().waitFor();result.ui.rendered=true;
     await page.reload();await library.waitFor();
     await page.locator('.workspace-switch').getByRole('button',{name:'问答',exact:true}).click();
     await page.locator('.recent-list .conversation-item').first().click();
     await page.locator('.user-message').filter({hasText:row.question}).waitFor();result.ui.history=true;
     const refs=page.locator('article.answer').last().locator('button[data-citation],button[data-cite]');
     if(await refs.count()){
      await refs.first().click();await page.getByRole('dialog',{name:'引用原文',exact:true}).waitFor();
      result.ui.citation_opened=true;
     }else result.ui.citation_opened=false;
    }catch(error){result.ui.error=error.message;}
   }catch(error){result.error=String(error.message).slice(0,400)}
   finally{await page.close()}
   results.push(result);persist();
   console.log(JSON.stringify({topic:result.topic,completed:!!result.answer,
    matched_source:!!result.matched_source,persisted:!!result.persisted,ui:result.ui,error:!!result.error}));
   // A missing answer may mean unavailable credentials; avoid repeated calls.
   if(!result.answer)break;
  }
 }finally{await browser.close()}
}
main().catch(error=>{console.error('真实问答验收中断：'+error.message);process.exitCode=1});
