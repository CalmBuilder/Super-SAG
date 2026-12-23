const assert=require('node:assert/strict');
const fs=require('node:fs');
const os=require('node:os');
const path=require('node:path');
const {execFileSync,spawn}=require('node:child_process');
const {createServer}=require('node:net');
const {randomUUID,createHash}=require('node:crypto');
const {once}=require('node:events');
const {chromium}=require('playwright-core');
const stage=fs.mkdtempSync(path.join(os.tmpdir(),'sag-workbench-parity-'));
const base=path.resolve(process.env.SAG_BASELINE_BINARY||'qa/enterprise-acceptance/v15-personal-baseline/sag');
const candidate=path.resolve(process.env.SAG_TEST_BINARY||'src-tauri/bin/development/sag');
const layouts=[{width:1280,height:900},{width:390,height:844}];
const personal=path.join(stage,'personal');
const enterprise=path.join(stage,'enterprise');
const vault='运维资料';
const secondary='演示分部';
const root='值班与巡检';
const secret=randomUUID();
const library=page=>page.getByRole('region',{name:'文件列表'});
const sidebar=page=>page.locator('#workspace-sidebar');
const nav=page=>page.locator('.workspace-switch');
const identify=page=>page.getByLabel('知识库',{exact:true});
const registry=[];
function cli(bin,data,args,stdin){
 const result=execFileSync(bin,args,{encoding:'utf8',stdio:['pipe','pipe','pipe'],timeout:30000,input:stdin,
   env:{...process.env,SAG_DATA_DIR:data,SAG_DESKTOP_DATA_DIR:data}});
 return result.trim();
}
function business(args,stdin){return cli(candidate,enterprise,['enterprise','--data-dir',enterprise,...args],stdin)}
async function port(){
 const server=createServer();
 server.listen(0,'127.0.0.1');await once(server,'listening');
 const number=server.address().port; await new Promise(resolve=>server.close(resolve));
 return number;
}
async function prepare(){
 const [local,tenant]=await Promise.all([port(),port()]);
 fs.mkdirSync(personal);
 cli(base,personal,['api','web','start','--host','127.0.0.1','--port',String(local)]);
 cli(base,personal,['api','web','access-code','on']);
 const code=cli(base,personal,['api','web','code']);
 business(['init','--login','owner','--tenant',vault,'--password-stdin'],secret+'\n');
 for(const login of ['guided-reader','guided-editor','guided-admin'])business(['add-user','--login',login,'--password-stdin'],secret+'\n');
 business(['add-tenant','--tenant-id',randomUUID(),'--tenant',secondary,'--owner','owner']);
 const fd=fs.openSync(path.join(stage,'enterprise.log'),'w',0o600);
 const service=spawn(candidate,['enterprise','--data-dir',enterprise,'serve','--port',String(tenant)],{stdio:['ignore',fd,fd]});
 registry.push(service);
 fs.closeSync(fd);
 const wait=async(url)=>{
  for(let i=0;i<80;i++){
   if(await fetch(url).then(r=>r.ok).catch(()=>false))return;
   await new Promise(resolve=>setTimeout(resolve,100));
  }
  assert.fail('Service did not start');
 };
 const personalURL='http://127.0.0.1:'+local;
 const enterpriseURL='http://127.0.0.1:'+tenant;
 await Promise.all([wait(personalURL),wait(enterpriseURL)]);
 return {personalURL,enterpriseURL,code};
}
async function login(browser,url,user='owner'){
 const context=await browser.newContext({locale:'zh-CN',viewport:layouts[0],reducedMotion:'reduce'});
 const page=await context.newPage();
 page.setDefaultTimeout(9000);
 await page.goto(url);
 await page.getByLabel('账号',{exact:true}).fill(user);
 await page.getByLabel('口令',{exact:true}).fill(secret);
 await page.getByRole('button',{name:'登录',exact:true}).click();
 await identify(page).waitFor();
 return page;
}
async function create(page,name,area=library(page)){
 await area.getByRole('button',{name:'创建文件夹',exact:true}).click();
 const dialog=page.getByRole('dialog',{name:'创建文件夹',exact:true});
 await dialog.getByRole('textbox',{name:'文件夹名称'}).fill(name);
 await dialog.getByRole('button',{name:'创建',exact:true}).click();
 await library(page).getByRole('heading',{name,exact:true}).waitFor();
}
async function upload(page,label,selection){
 const dialog=page.waitForEvent('filechooser');
 await library(page).getByRole('button',{name:label,exact:true}).click();
 await (await dialog).setFiles(selection);
 await library(page).getByText('已上传 1 个文件',{exact:true}).waitFor();
}
const index=[['设备巡检清单.md','设备巡检编号为 SAG905。每日检查电源与风扇。'],
 ['服务交接流程.md','每次交接要确认告警、备份与待办。'],
 ['故障响应手册.md','先核对监控告警，再通知值班人员。']];
function markdown(name,body){return { name,mimeType:'text/markdown',buffer:Buffer.from('# '+name+'\n\n'+body+'\n')}}
const expectOverflow=async page=>assert(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth));
async function verifyWorkspace(page,kind){
 const errors=[];
 page.on('pageerror',e=>errors.push(e.message));
 await library(page).waitFor();
 assert.deepEqual(await nav(page).getByRole('button').allTextContents(),['问答','搜索','文件']);
 await create(page,root,sidebar(page));
 await create(page,'常用流程');
 await library(page).getByRole('button',{name:'返回上层'}).click();
 for(const [name,body] of index)await upload(page,'上传文件',markdown(name,body));
 const nested=path.join(stage,'值班资料包');
 fs.mkdirSync(path.join(nested,'交接'),{recursive:true});
 fs.writeFileSync(path.join(nested,'交接','值班说明.md'),'# 值班说明\n\n工作日早上九点交接。');
 await upload(page,'上传文件夹',nested);
 await library(page).getByRole('button',{name:'值班资料包',exact:true}).click();
 await library(page).getByRole('button',{name:'交接',exact:true}).click();
 await library(page).getByRole('button',{name:'值班说明.md',exact:true}).waitFor();
 await library(page).getByRole('button',{name:'返回上层'}).click();
 await library(page).getByRole('button',{name:'返回上层'}).click();
 const target=library(page).getByRole('button',{name:'设备巡检清单.md',exact:true});
 await page.waitForFunction(()=>[...document.querySelectorAll('.simple-file-entry')].some(row=>
  row.textContent.includes('设备巡检清单.md')&&!row.classList.contains('unindexed')));
 await target.click();
 await page.locator('#rich-editor').getByText(/每日检查电源与风扇/).first().waitFor();
 await page.getByTitle('返回文件夹',{exact:true}).click();
 await target.waitFor();
 const desktop={sidebar:await sidebar(page).boundingBox(),navigation:await nav(page).boundingBox()};
 await page.screenshot({animations:'disabled',path:path.join(stage,kind+'-1280.png')});
 await nav(page).getByRole('button',{name:/^搜索/}).click();
 const query=page.getByRole('textbox',{name:'搜索关键词'});
 await query.fill('SAG905');
 await page.getByRole('button',{name:'搜索文件',exact:true}).click();
 await page.locator('.search-results').getByText(/设备巡检清单\.md/).first().waitFor();
 await page.locator('.search-mode').click();
 await page.locator('.ui-select-option').getByText('按名称',{exact:true}).click();
 await page.getByRole('button',{name:'搜索文件',exact:true}).waitFor();
 await query.fill('常用流程');
 await page.getByRole('button',{name:'搜索文件',exact:true}).click();
 await page.getByRole('button',{name:/常用流程/}).last().waitFor();
 await nav(page).getByRole('button',{name:'问答',exact:true}).click();
 await page.locator('.composer textarea').waitFor();
 await nav(page).getByRole('button',{name:'文件',exact:true}).click();
 await target.waitFor();
 await page.setViewportSize(layouts[1]);
 await expectOverflow(page);
 await sidebar(page).waitFor({state:'hidden'});
 await page.getByRole('button',{name:'展开侧边栏'}).click();
 await sidebar(page).waitFor();
 await sidebar(page).getByRole('button',{name:'收起侧边栏'}).click();
 await target.click();
 await page.locator('#rich-editor').getByText(/每日检查电源与风扇/).first().waitFor();
 await expectOverflow(page);
 await page.getByTitle('返回文件夹',{exact:true}).click();
 await target.waitFor();
 if(kind==='enterprise')await page.getByRole('button',{name:'切换租户'}).waitFor();
 await page.screenshot({animations:'disabled',path:path.join(stage,kind+'-390.png')});
 assert.deepEqual(errors,[]);
 console.log(kind+' 通过目录、上传文件夹、索引、原文、两种搜索和双视口工作台');
 return desktop;
}
async function settingsPages(page,kind){
 await page.setViewportSize(layouts[0]);
 await page.getByRole('button',{name:'设置',exact:true}).click();
 const dialog=page.getByRole('dialog',{name:'设置'}),nav=dialog.locator('nav.settings-nav');
 const pages=[['通用','文档默认打开方式'],['外观','文档字号'],['快捷键','搜索文件'],
  ['数据源','在线数据源'],['文件设置','索引文件类型'],['模型设置','接口地址'],
  ['问答设置','提示词'],['搜索设置','SAG2'],['CLI设置','CLI'],['远程服务','API'],
  ['网络代理','代理模式'],['数据与隐私','应用数据位置'],['关于','Super-SAG']];
 for(const [name,marker] of pages){
  const button=nav.getByRole('button',{name,exact:true});await button.click();
  await nav.locator('button[aria-current=page]').filter({hasText:name}).waitFor();
  assert((await dialog.locator('.settings-content').innerText()).includes(marker),`${kind}: ${name} 缺少 ${marker}`);
 }
 await dialog.getByRole('button',{name:'关闭设置',exact:true}).click();
 await dialog.waitFor({state:'hidden'});
 console.log(kind+' 13 个 Web 设置页面及核心内容可打开');
}
async function office(page,route,body){
 return page.evaluate(async({route,body})=>{
  const session=await (await fetch('/enterprise/session')).json();
  const headers={'X-Sag-Tenant':session.tenant_id??'','X-Sag-Scope':String(session.scope_version),'Content-Type':'application/json'};
  const response=await fetch('/enterprise/'+route,{method:body===undefined?'GET':'POST',headers,body:body===undefined?undefined:JSON.stringify(body)});
  if(!response.ok)throw new Error('Request failed '+route+' '+response.status);
  return response.json();
 },{route,body});
}
async function originalEditorAndHelp(owner, url) {
 await owner.setViewportSize(layouts[0]);
 const files=library(owner);
 await files.getByRole('button',{name:'新建文档',exact:true}).click();
 await owner.getByRole('textbox',{name:'文件名',exact:true}).fill('月度巡检.md');
 await owner.locator('#rich-editor [contenteditable="true"]').first().fill('月度巡检示例测试文档。');
 await owner.getByRole('button',{name:'保存',exact:true}).click();
 await owner.getByRole('status').filter({hasText:'文件已保存'}).first().waitFor();
 await owner.getByTitle('返回文件夹',{exact:true}).click();
 await files.getByRole('button',{name:'月度巡检.md',exact:true}).waitFor();

 await nav(owner).getByRole('button',{name:'问答',exact:true}).click();
 const composer=owner.locator('.composer textarea');
 await composer.waitFor();
 const draft='未提交的验收草稿';
 const save=owner.waitForResponse(response=>response.url().endsWith('/enterprise/draft')
   && response.request().method()==='POST' && response.request().postDataJSON()?.question===draft && response.ok());
 await composer.fill(draft);await save;
 await owner.goto(url);
 await files.waitFor();
 await nav(owner).getByRole('button',{name:'问答',exact:true}).click();
 await composer.waitFor();
 assert.equal(await composer.inputValue(),draft);
 await owner.getByRole('button',{name:'Super-SAG 助手',exact:true}).click();
 await owner.locator('.composer textarea').fill('如何创建文件夹和上传文件？');
 await owner.getByRole('button',{name:'发送问题',exact:true}).click();
 await owner.locator('article.answer .answer-text').first().waitFor();
 await owner.getByRole('button',{name:'发送问题',exact:true}).waitFor({timeout:25000});
 assert((await owner.locator('article.answer .answer-text').first().innerText()).trim());
 await nav(owner).getByRole('button',{name:'文件',exact:true}).click();
 await files.waitFor();
 console.log('通过原 Markdown 编辑器、租户问答草稿回读与内置助手');
}
async function roleChecks(browser,owner,url){
 await owner.setViewportSize(layouts[0]);
 const assignments={};
 for(const user of ['guided-reader','guided-editor','guided-admin']){
  assignments[user]=(await office(owner,'invite',{login:user})).member_id;
 }
 const members={};
 for(const user of Object.keys(assignments)){
  const page=await login(browser,url,user);
  const confirmation=page.getByRole('button',{name:'确认加入',exact:true});
  await confirmation.click();
  await confirmation.waitFor({state:'hidden'});
  members[user]=page;
 }
 const candidate=(await office(owner,'members')).find(row=>row.id===assignments['guided-admin']);
 await office(owner,'member',{member_id:candidate.id,action:'admin',acl_version:candidate.acl_version});
 await sidebar(owner).getByRole('button',{name:root+' 的文件夹选项',exact:true}).click();
 await owner.getByRole('menuitem',{name:'目录授权',exact:true}).click();
 const permissions=owner.getByRole('dialog',{name:'目录授权',exact:true});
 for(const [user,level] of [['guided-reader','只读'],['guided-editor','编辑']]){
  await permissions.getByLabel('授权对象',{exact:true}).selectOption(assignments[user]);
  await permissions.getByLabel('目录权限',{exact:true}).selectOption({label:level});
  await permissions.getByRole('button',{name:'添加授权',exact:true}).click();
 }
 await permissions.getByRole('button',{name:'保存',exact:true}).click();
 await permissions.waitFor({state:'hidden'});
 for(const [user,page] of Object.entries(members)){
  await identify(page).selectOption({label:vault});
  await library(page).waitFor();
  if(user==='guided-admin'){
   await library(page).getByRole('heading',{name:'已索引文件',exact:true}).waitFor();
   assert.equal(await library(page).getByRole('button',{name:/设备巡检/}).count(),0);
   await library(page).getByRole('button',{name:'创建文件夹',exact:true}).waitFor();
  }else{
   await library(page).getByRole('heading',{name:root,exact:true}).waitFor();
   await library(page).getByRole('button',{name:'设备巡检清单.md',exact:true}).waitFor();
   assert.equal(await library(page).getByRole('button',{name:'上传文件',exact:true}).count(),user==='guided-editor'?1:0);
   if(user==='guided-editor')await create(page,'交接待办');
  }
  await page.close();
 }
 await owner.getByRole('button',{name:'切换租户',exact:true}).click();
 const other=await owner.context().newPage();
 await other.goto(url);
 await library(other).getByRole('heading',{name:root,exact:true}).waitFor();
 await identify(owner).selectOption({label:secondary});
 await library(owner).getByRole('heading',{name:'已索引文件',exact:true}).waitFor();
 assert.equal(await library(owner).getByRole('button',{name:/设备巡检清单/}).count(),0);
 await identify(other).waitFor();
 await library(other).waitFor({state:'hidden'});
 await other.close();
 console.log('只读、可写、无资料权限的管理员及旧标签页切租户隔离通过');
}
(async()=>{
 const urls=await prepare();
 const browser=await chromium.launch({headless:true,
  ...(process.env.CHROMIUM_PATH ? {executablePath:process.env.CHROMIUM_PATH} : {}),
  args:['--no-proxy-server','--no-sandbox']});
 try{
  const single=await browser.newPage({locale:'zh-CN',viewport:layouts[0],reducedMotion:'reduce'});
  single.setDefaultTimeout(9000);
  await single.goto(urls.personalURL);
  await single.locator('#web-code').fill(urls.code);
  await single.getByRole('button',{name:'进入知识库'}).click();
  const owner=await login(browser,urls.enterpriseURL);
  await identify(owner).selectOption({label:vault});
  let results;
  try{results=await Promise.all([verifyWorkspace(single,'personal'),verifyWorkspace(owner,'enterprise')])}
  catch(error){
   for(const [name,page] of [['personal',single],['enterprise',owner]]){
    await page.screenshot({path:path.join(stage,name+'-error.png')}).catch(()=>{});
    fs.writeFileSync(path.join(stage,name+'-error.txt'),await page.locator('body').innerText().catch(()=>''));
   }
   throw error;
  }
  assert.equal(results[0].sidebar.width,results[1].sidebar.width);
  assert.equal(results[0].navigation.width,results[1].navigation.width);
  await settingsPages(single,'personal');
  await settingsPages(owner,'enterprise');
  await originalEditorAndHelp(owner,urls.enterpriseURL);
  await roleChecks(browser,owner,urls.enterpriseURL);
  const digest=file=>createHash('sha256').update(fs.readFileSync(file)).digest('hex');
  const report={baseline:'669b4b29d3806b3087e4a3fa9cc4833e727a8701',baseline_sha256:digest(base),
    candidate_sha256:digest(candidate),build:JSON.parse(cli(candidate,enterprise,['--build-info'])).build_id,
    layouts,results,roles:'passed',web_settings_pages:13,source:'synthetic',cleanup:'temporary instances removed'};
  if(process.env.SAG_TEST_REPORT)fs.writeFileSync(process.env.SAG_TEST_REPORT,JSON.stringify(report,null,2)+'\n');
  console.log('PASS: 个人版和企业版工作台对照及角色隔离。');
 }finally{await browser.close();}
})().catch(error=>{console.error(error.stack);process.exitCode=1}).finally(async()=>{
 const stopped=registry.filter(service=>service.exitCode===null).map(service=>{
  service.kill('SIGTERM');return Promise.race([once(service,'close'),new Promise(resolve=>setTimeout(resolve,5000))]);
 });
 try{cli(base,personal,['service','stop']);}catch{}
 await Promise.all(stopped);
 fs.rmSync(stage,{recursive:true,force:true});
});
