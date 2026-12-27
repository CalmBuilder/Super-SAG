// Browser-only acceptance after synthetic setup. No API credentials reach this process.
const assert=require('node:assert/strict');
const {chromium}=require('playwright-core');
const fs=require('node:fs');
const path=require('node:path');
const input=JSON.parse(fs.readFileSync(0,'utf8'));
const {origin,source,recipient,live}=input;
const button=(p,name)=>p.getByRole('button',{name,exact:true});
const item=(p,name)=>p.getByRole('option',{name,exact:true});
const errors=[];
const screens=process.env.SAG_SHARING_SCREENSHOTS;
async function capture(page,name){
 if(screens&&!live)await page.screenshot({animations:'disabled',path:path.join(screens,name+'.png')});
}
async function login(browser,login,tid){
 const page=await browser.newPage({locale:'zh-CN',viewport:{width:1280,height:840}});
 page.setDefaultTimeout(10000);
 page.on('pageerror',e=>{errors.push(e.message);console.error(e.message.slice(0,140))});
 // Chromium may discard the completed streaming response from the protocol cache.
 await page.addInitScript(()=>{
  const send=window.fetch;
  window.fetch=async(...args)=>{
   const response=await send(...args);
   if(response.url===location.origin+'/enterprise/ask')
    response.clone().text().then(text=>{window.acceptanceFrames=text});
   return response;
  };
 });
 await page.goto(origin);
 await page.locator('#enterprise-user').fill(login);
 await page.locator('#enterprise-password').fill(input.password);
 await page.locator('.login-card button.primary').click();
 await page.locator('#enterprise-tenant').selectOption(tid);
 await button(page,'企业管理').waitFor();
 return page;
}
async function english(page){
 await button(page,'设置').click();
 await button(page,'界面语言').click();
 await item(page,'English').click();
 await button(page,'Save settings').click();
 await page.getByRole('dialog').waitFor({state:'hidden'});
 await button(page,'Enterprise management').waitFor();
}
async function manage(page){
 await button(page,'企业管理').click();
 await button(page.locator('.management nav'),'目录授权').click();
 await button(page,'管理共享').click();
}
async function mutate(page,name,action){
 const [r]=await Promise.all([
  page.waitForResponse(r=>r.url().endsWith('/enterprise/folder/shares')&&r.request().method()==='POST'),
  button(page,name).click(),
 ]);
 assert.equal(r.status(),200,action);
 const payload=r.request().postDataJSON();
 assert.equal(payload.action,action);
 return payload;
}
async function run(browser){
 const manager=await login(browser,'employee',source);
 await manage(manager);
 await button(manager,'共享目录').click();
 await item(manager,'部门资料').click();
 await button(manager,'申请共享').waitFor();
 const details=manager.locator('.sharing .details');
 assert.match(await details.innerText(),/差旅制度/);
 assert.doesNotMatch(await details.innerText(),/个人单据|技术部|行政部/);
 await mutate(manager,'申请共享','apply');
 await manager.getByText(/等待同时有目录管理权/).waitFor();
 assert.equal(await button(manager,'确认发布共享').count(),0);
 await manager.close();
 const owner=await login(browser,'owner',source);
 await manage(owner);
 await button(owner,'核对范围').click();
 const review=owner.locator('.sharing .details');
 await button(owner,'确认发布共享').waitFor();
 const text=await review.innerText();
 for(const keyword of ['差旅制度','技术部','行政部','以后加入','默认不向模型发送'])assert(text.includes(keyword),keyword);
 assert(!text.includes('个人单据'));
 await owner.mouse.move(0,0);
 await capture(owner,'publish');
 if(screens&&!live){
  const other=await login(browser,'applicant',source);
  await english(other);
  await button(other,'Enterprise management').click();
  await button(other.locator('.management nav'),'Folder access').click();
  await button(other,'Manage sharing').click();
  await button(other,'Review scope').click();
  await button(other,'Confirm sharing').waitFor();
  await other.locator('#notice').waitFor({state:'hidden'});
  await other.mouse.move(0,0);
  await capture(other,'publish-en');
  await other.close();
 }
 await owner.setViewportSize({width:390,height:844});
 await capture(owner,'publish-mobile');
 assert(await review.evaluate(el=>el.scrollWidth<=el.clientWidth+1));
 await owner.setViewportSize({width:1280,height:840});
 await button(owner,'添加模型许可').click();
 await owner.getByLabel('完整接口地址',{exact:true}).fill(input.endpoint);
 await owner.getByLabel('模型名',{exact:true}).fill(input.model);
 const published=await mutate(owner,'确认发布共享','confirm');
 assert.deepEqual(published.folder_ids.sort(),input.folders);
 assert.deepEqual(published.recipient_ids.sort(),input.recipients);
 assert.deepEqual(published.models,[{url:input.endpoint,model:input.model,proxy:'direct'}]);
 await owner.getByText('已发布只读共享。',{exact:true}).waitFor();
 console.log('PASS directory manager applies, department owner verifies audience, inherited scope and model before confirmation');
 const page=await login(browser,'employee',recipient);
 const nav=page.locator('.workspace-switch');
 await nav.getByRole('button',{name:/^搜索/}).click();
 await page.locator('.search-page .scope-button').click();
 const dialog=page.getByRole('dialog',{name:'选择查询范围'});
 const [listing]=await Promise.all([page.waitForResponse(r=>r.url().endsWith('/enterprise/shared')),button(dialog,'公司共享').click()]);
 const {files}=await listing.json();
 assert.equal(files.length,1);
 const [row]=files;
 assert.equal(row.name,'报销指南.md');assert.equal(row.source_tenant_id,source);assert.equal(row.source_name,'财务部');
 assert.equal(row.folder_name,'差旅制度');assert.equal(row.can_download_original,false);
 assert.equal(row.indexed_sha256,input.sha256);
 const option=dialog.locator('.shared-row');
 await option.waitFor();
 const visible=await option.innerText();
 assert(visible.includes('星河实业')&&visible.includes('只读')&&visible.includes('财务部'));
 const box=option.getByRole('checkbox');
 assert.equal(await box.isChecked(),false);
 await box.check();
 await button(option,'查看正文').click();
 await dialog.locator('pre').filter({hasText:'17 个工作日'}).waitFor();
 await page.mouse.move(0,0);
 await capture(page,'select');
 if(screens&&!live){
  const other=await login(browser,'owner',recipient);
  await english(other);
  await other.locator('.workspace-switch button').nth(1).click();
  await other.locator('.search-page .scope-button').click();
  const scope=other.getByRole('dialog');
  await button(scope,'Organization sharing').click();
  await scope.locator('.shared-row').getByRole('checkbox').check();
  await button(scope,'Read text').click();
  await scope.locator('pre').filter({hasText:'17 个工作日'}).waitFor();
  await other.locator('#notice').waitFor({state:'hidden'});
  await other.mouse.move(0,0);
  await capture(other,'select-en');
  await other.close();
 }
 await button(dialog,'应用').click();
 if(await page.locator('.search-mode').innerText()!=='快速'){
  await page.locator('.search-mode').click();await item(page,'快速').click();
 }
 await page.getByRole('textbox',{name:'搜索关键词'}).fill('ApprovalText740');
 const [search]=await Promise.all([page.waitForResponse(r=>r.url().endsWith('/enterprise/search')),button(page,'搜索文件').click()]);
 assert.deepEqual(search.request().postDataJSON().scope,[row.file_id]);
 assert.equal((await search.json()).hits[0].file_id,row.file_id);
 await page.locator('.search-results').getByText(/报销指南\.md/).first().waitFor();
 await page.locator('.search-preview').getByText(/17 个工作日/).first().waitFor();
 console.log('PASS recipient selects a single source, checks indexed text and quick search in the workbench');
 await button(nav,'问答').click();
 const composer=page.locator('.composer');
 const question='根据《报销指南》，青岚计划的差旅报销须在返程后多少个工作日内提交？请引用原文。';
 await composer.locator('textarea').fill(question);
 const [response]=await Promise.all([page.waitForResponse(r=>r.url().endsWith('/enterprise/ask'),{timeout:250000}),button(composer,'发送问题').click()]);
 const sent=response.request().postDataJSON();
 assert.deepEqual(sent.scope,[row.file_id]);assert.equal(sent.model,input.model);assert.equal(sent.conversation_id,null);
 await page.waitForFunction(()=>window.acceptanceFrames,undefined,{timeout:250000});
 const frames=(await page.evaluate(()=>window.acceptanceFrames)).trim().split('\n').map(JSON.parse);
 const complete=frames.at(-1).value;
 assert.equal(frames.at(-1).type,'complete',frames.at(-1).code||'no answer');
 const {answer,citations}=complete.turn;
 const evidence=citations.find(c=>c.file_id===row.file_id&&c.revision===row.revision&&c.indexed_sha256===row.indexed_sha256);
 console.log(JSON.stringify({model:input.model,conversation_id:complete.conversation_id,answer,request_id:complete.request_id,source:evidence?.content,sha256:row.indexed_sha256,revision:row.revision,file_id:row.file_id}));
 assert(evidence,'incorrect file identity, revision or indexed content');
 assert.equal(evidence.sha256,input.sha256);
 assert.match(evidence.content,/17 个工作日/);
 assert.match(answer.replace(/\*+/g,''),live?/17\s*(个)?工作日/:/VerifiedApproval740/);
 assert.equal(complete.conversation.shared,true);
 const chat=complete.conversation;
 const visibleAnswer=()=>page.locator('article.answer').last().locator('.answer-text:visible')
  .filter({hasText:live?/17\s*(个)?工作日/:/VerifiedApproval740/}).first().waitFor();
 await visibleAnswer();
 assert.equal(await button(page,'保存为笔记').count(),0);
 const workspaceUrl=page.url();await page.goto('about:blank');
 const history=page.waitForResponse(r=>r.url().endsWith('/enterprise/conversations')&&r.ok());
 await page.goto(workspaceUrl);
 const saved=(await (await history).json()).find(c=>c.id===chat.id);
 assert.equal(saved.messages.at(-1).answer,answer);assert.equal(saved.shared,true);
 await button(nav,'问答').click();
 await button(page.locator('.recent-list'),saved.title).click();
 await page.locator('.user-message').filter({hasText:question}).waitFor();
 await visibleAnswer();
 assert.equal(await button(page,'保存为笔记').count(),0);
 await page.locator('article.answer button[data-citation],article.answer button[data-cite]').first().click();
 const citation=page.getByRole('dialog',{name:'引用原文'});
 await citation.locator('.citation-document').getByText(/17 个工作日/).first().waitFor();
 assert.equal(await button(citation,'下载原件').count(),0);
 console.log('PASS persisted answer, exact original citation, reopened history, note action hidden');
 await button(owner,'撤回共享').click();
 await mutate(owner,'确认撤回','revoke');
 await owner.getByText('已撤回共享。',{exact:true}).waitFor();
 await citation.waitFor({state:'detached'});
 await button(page.locator('.recent-list'),saved.title).waitFor({state:'hidden'});
 assert.equal(await page.locator('article.answer').count(),0);
 assert.deepEqual(errors,[]);
 console.log('PASS Chromium',browser.version(),'withdrawal closes the open citation and removes history');
}
(async()=>{
 const browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH,args:['--no-proxy-server']});
 try{await run(browser)}
 finally{await browser.close()}
})().catch(e=>{console.error(e.stack);process.exitCode=1});
