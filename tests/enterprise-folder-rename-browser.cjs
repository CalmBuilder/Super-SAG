// Exercise the real Linux directories through actual browser rename commands.
const assert = require('node:assert/strict');
const {createHash, randomUUID} = require('node:crypto');
const fs = require('node:fs');
const net = require('node:net');
const os = require('node:os');
const path = require('node:path');
const {spawn, execFile} = require('node:child_process');
const {chromium} = require('playwright-core');
const loopback = '127.0.0.1';
const delay = ms => new Promise(resolve => setTimeout(resolve, ms));
const sha256 = value => createHash('sha256').update(value).digest('hex');

async function freePort(){
 const server=net.createServer();
 await new Promise((resolve,reject)=>server.once('error',reject).listen(0,loopback,resolve));
 const port=server.address().port;
 await new Promise(resolve=>server.close(resolve));
 return port;
}

async function waitFor(check, timeout=30000){
 const end=Date.now()+timeout;
 let error;
 while(Date.now()<end){
  try { if(await check())return; } catch(e){error=e;}
  await delay(160);
 }
 throw error??new Error('Timed out waiting for the enterprise service or index');
}

async function command(binary,data,...args){
 // The fixture password is sent on stdin and never printed.
 const result=await new Promise((resolve,reject)=>{
  const child=execFile(binary,['enterprise','--data-dir',data,...args],{timeout:90000},(err,stdout)=>err?reject(err):resolve(stdout));
  const secret=args.includes('--key-stdin')?process.env.DEEPSEEK_API_KEY:password;
  child.stdin.end(secret+'\n');
 });
 return result.trim();
}

const password=randomUUID();
const verifyModel=process.env.SAG_ENTERPRISE_RENAME_REAL_MODEL==='1';
const gold='PX-73819';

async function main(){
 const binary=path.resolve(process.argv[2]);
 const previous=process.argv[3]&&path.resolve(process.argv[3]);
 const temp=fs.mkdtempSync(path.join(os.tmpdir(),'sag-enterprise-rename-'));
 const data=path.join(temp,'instance');
 const port=await freePort(),origin=`http://${loopback}:${port}`;
 const tenant=(await command(previous||binary,data,'init','--login','owner','--tenant','目录改名回归库','--password-stdin')).split(/\s+/).at(-1);
 const library=path.join(data,'tenants',tenant,'web-library');
 const original=Buffer.from('# 夜班流程\n\n物理改名后仍可检索 RENAME-LNX-45831。\n夜班交接必须在台位 '+gold+' 完成。\n');
 await command(previous||binary,data,'add-user','--login','reader','--password-stdin');
 const browser=await chromium.launch({
  ...(process.env.CHROMIUM_PATH?{executablePath:process.env.CHROMIUM_PATH}:{}),
  args:['--no-proxy-server','--no-sandbox'],
 });
 let server;
 async function start(binary){
  const log=fs.openSync(path.join(temp,'service.log'),'a');
  server=spawn(binary,['enterprise','--data-dir',data,'serve','--host',loopback,'--port',String(port)],{stdio:['ignore',log,log]});
  fs.closeSync(log);
  await waitFor(async()=>(await fetch(origin)).ok);
 }
 async function stop(){
  if(!server||server.exitCode!==null)return;
  const done=new Promise(resolve=>server.once('exit',resolve));
  server.kill();
  let timer;
  try {
   await Promise.race([done,new Promise((_,reject)=>{
    timer=setTimeout(()=>{server.kill('SIGKILL');reject(new Error('Enterprise service did not stop'));},8000);
   })]);
  } finally { clearTimeout(timer); }
 }
 async function login(login){
  const page=await browser.newPage({locale:'zh-CN',viewport:{width:1300,height:850}});
  page.setDefaultTimeout(12000);
  if(verifyModel)await page.addInitScript(()=>{
   const fetchRequest=window.fetch.bind(window);
   window.fetch=async(input,options)=>{
    const response=await fetchRequest(input,options);
    if(String(input)==='/enterprise/ask'){
     const result={};window.sagRenameAnswer=result;
     response.clone().text().then(body=>{result.body=body;},error=>{result.error=String(error);});
    }
    return response;
   };
  });
  await page.goto(origin);
  await page.getByLabel('账号',{exact:true}).fill(login);
  await page.getByLabel('口令',{exact:true}).fill(password);
  await page.getByRole('button',{name:'登录',exact:true}).click();
  await page.getByLabel('知识库',{exact:true}).selectOption(tenant);
  return page;
 }
 function request(page,route,payload,query){
  return page.evaluate(async({route,payload,query})=>{
   const who=await(await fetch('/enterprise/session')).json();
   const headers={'X-Sag-Tenant':who.tenant_id,'X-Sag-Scope':String(who.scope_version)};
   let body;
   if(payload!==undefined){
    if(query)body=new Uint8Array(payload);
    else{headers['Content-Type']='application/json';body=JSON.stringify(payload);}
   }
   const res=await fetch('/enterprise/'+route+(query?'?'+new URLSearchParams(query):''),{method:body===undefined?'GET':'POST',headers,body});
   if(route==='file/download')return{status:res.status,bytes:[...new Uint8Array(await res.arrayBuffer())]};
   return{status:res.status,body:await res.json()};
  },{route,payload,query});
 }
 async function ok(page,route,data,query){
  const res=await request(page,route,data,query);
  assert.equal(res.status,200,JSON.stringify(res.body));
  return res.body;
 }
 async function renameDialog(page,oldName){
  await page.locator('#workspace-sidebar').getByRole('button',{name:oldName+' 的文件夹选项',exact:true}).click();
  await page.getByRole('menuitem',{name:'重命名',exact:true}).click();
  const dialog=page.getByRole('dialog',{name:'重命名文件夹',exact:true});
  await dialog.waitFor();
  return dialog;
 }
 async function submitRename(page,dialog,name,expected=200){
  await dialog.getByLabel('文件夹名称',{exact:true}).fill(name);
  const end=Date.now()+12000;
  for(;;){
   const received=page.waitForResponse(res=>res.url().endsWith('/enterprise/folder/rename'));
   await dialog.getByRole('button',{name:'保存',exact:true}).click();
   const response=await received;
   if(response.status()===expected)break;
   const body=await response.json();
   if(expected!==200||body.error?.code!=='folder_busy'||Date.now()>=end){
    throw Error(JSON.stringify({name,status:response.status(),body}));
   }
   await delay(350);
  }
  if(expected===200)await dialog.waitFor({state:'hidden'});
  else {
   await dialog.getByRole('alert').waitFor();
   await dialog.getByRole('button',{name:'取消',exact:true}).click();
  }
 }
 async function rename(page,oldName,name,expected=200){
  await submitRename(page,await renameDialog(page,oldName),name,expected);
 }
 try{
  await start(previous||binary);
  let owner=await login('owner');
  const top=await ok(owner,'folder/create',{name:'旧资料',parent_id:null,operation_id:randomUUID()});
  const child=await ok(owner,'folder/create',{name:'夜班',parent_id:top.folder_id,operation_id:randomUUID()});
  const file=await ok(owner,'upload',[...original],{target:JSON.stringify({name:'流程.md',folder_id:child.folder_id,operation_id:randomUUID()})});
  const member=await ok(owner,'invite',{login:'reader'});
  const reader=await browser.newPage({locale:'zh-CN'});
  await reader.goto(origin);
  await reader.getByLabel('账号',{exact:true}).fill('reader');
  await reader.getByLabel('口令',{exact:true}).fill(password);
  await reader.getByRole('button',{name:'登录',exact:true}).click();
  await reader.getByRole('button',{name:'确认加入',exact:true}).click();
  await reader.getByLabel('知识库',{exact:true}).selectOption(tenant);
  const from=path.join(library,'旧资料','夜班','流程.md');
  assert.equal(sha256(fs.readFileSync(from)),sha256(original));
  const session=await ok(owner,'session');
  const {acl_version}=await ok(owner,'folder/permissions',undefined,{folder_id:top.folder_id});
  await ok(owner,'folder/permissions',{folder_id:top.folder_id,custom:true,acl_version,grants:[
   {member_id:session.member_id,level:3},{member_id:member.member_id,level:1},
  ]});
  await reader.close();
  let shown='旧资料';
  if(previous){
   await ok(owner,'folder/rename',{folder_id:top.folder_id,name:'旧网页显示名'});
   shown='旧网页显示名';
   assert(fs.existsSync(from));
   await owner.close();
   await stop();
   const migrated=await command(binary,data,'migrate');
   const repeated=await command(binary,data,'migrate');
   assert(migrated.length>0&&repeated.length>0);
   await start(binary);
   owner=await login('owner');
  }
  await waitFor(async()=>(
   await ok(owner,'workspace')).files.some(item=>item.id===file.id&&item.indexed));
  let real;
  if(verifyModel){
   assert(process.env.DEEPSEEK_API_KEY,'Real model acceptance requires the configured DeepSeek key');
   await command(binary,data,'configure-model','--tenant-id',tenant,'--kind','answer',
    '--url','https://api.deepseek.com/v1','--model','deepseek-flash','--key-stdin');
   const asker=await login('reader');
   await asker.locator('.workspace-switch').getByRole('button',{name:'问答',exact:true}).click();
   const composer=asker.locator('.composer');
   const question='夜班流程要求到哪个台位完成交接？请给出编号并引用原文。';
   await composer.getByRole('textbox').fill(question);
   await composer.getByRole('button',{name:'发送问题',exact:true}).click();
   await asker.waitForFunction(()=>window.sagRenameAnswer?.body||window.sagRenameAnswer?.error,undefined,{timeout:150000});
   const captured=await asker.evaluate(()=>window.sagRenameAnswer);
   assert(!captured.error,captured.error);
   const completed=captured.body.trim().split('\n').map(line=>JSON.parse(line)).find(frame=>frame.type==='complete')?.value;
   assert(completed?.turn?.answer.includes(gold),captured.body.slice(-600));
   assert(completed.turn.citations.some(source=>source.sha256===sha256(original)));
   real={id:completed.conversation_id,title:completed.conversation.title,question};
   await asker.close();
  }
  const sidebar=owner.locator('#workspace-sidebar');
  const busyRoot=path.join(library,'磁盘已存在');
  fs.mkdirSync(busyRoot);
  await rename(owner,shown,'磁盘已存在',409);
  assert(fs.existsSync(from)&&fs.statSync(busyRoot).isDirectory());
  await rename(owner,shown,'已归档资料');
  const afterRoot=path.join(library,'已归档资料','夜班','流程.md');
  assert(!fs.existsSync(path.join(library,'旧资料')));
  assert.equal(sha256(fs.readFileSync(afterRoot)),sha256(original));
  const collapsed=sidebar.getByRole('button',{name:'展开已归档资料',exact:true});
  if(await collapsed.count())await collapsed.click();
  await rename(owner,'夜班','交接');
  const final=path.join(library,'已归档资料','交接','流程.md');
  assert(!fs.existsSync(afterRoot));
  assert.equal(sha256(fs.readFileSync(final)),sha256(original));
  const limited=await login('reader');
  const state=await ok(limited,'workspace');
  assert(state.folders.some(folder=>folder.id===top.folder_id&&folder.name==='已归档资料'&&folder.level===1));
  assert(state.folders.some(folder=>folder.id===child.folder_id&&folder.name==='交接'&&folder.level===1));
  await limited.locator('#workspace-sidebar').getByRole('button',{name:'已归档资料',exact:true}).click({button:'right'});
  assert.equal(await limited.getByRole('menuitem',{name:'重命名',exact:true}).count(),0);
  assert.equal((await request(limited,'folder/rename',{folder_id:top.folder_id,name:'越权改名'})).status,404);
  await waitFor(async()=>(
   await ok(limited,'workspace')).files.some(item=>item.id===file.id&&item.revision===file.revision&&item.indexed));
  const downloaded=await request(limited,'file/download',undefined,{file_id:file.id,revision:String(file.revision)});
  assert.equal(downloaded.status,200);
  assert.equal(sha256(Buffer.from(downloaded.bytes)),sha256(original));
  const hits=await ok(limited,'search',{query:'RENAME-LNX-45831',mode:'quick'});
  assert(hits.hits.some(hit=>hit.file_id===file.id));
  await limited.close();
  await owner.close();
  await stop();
  await start(binary);
  const reopened=await login('reader');
  const persisted=await ok(reopened,'workspace');
  assert(persisted.folders.some(folder=>folder.id===child.folder_id&&folder.name==='交接'));
  assert.equal(sha256(fs.readFileSync(final)),sha256(original));
  if(real){
   await reopened.locator('.workspace-switch').getByRole('button',{name:'问答',exact:true}).click();
   await reopened.locator('.recent-list').getByRole('button',{name:real.title,exact:true}).click();
   await reopened.locator('.user-message').filter({hasText:real.question}).waitFor();
   const answer=reopened.locator('article.answer').last();
   await answer.getByText(gold,{exact:false}).filter({visible:true}).first().waitFor();
   await answer.locator('button[data-citation],button[data-cite]').filter({visible:true}).first().click();
   await reopened.getByRole('dialog',{name:'引用原文',exact:true}).locator('.citation-document')
    .getByText('夜班交接必须在台位 '+gold+' 完成。',{exact:false}).first().waitFor();
   console.log(JSON.stringify({real_model:'deepseek-flash',reopened_conversation:real.id,answer:gold,original_citation_opened:true}));
  }
  console.log(JSON.stringify({passed:true,physical_root_renamed:true,physical_child_renamed:true,
   collision_preserved:true,read_only_denied:true,original_sha256:sha256(original),file_id_retained:true,
   index_hit:true,restarted:true,older_database_upgraded:!!previous}));
 }finally{
  await browser.close();
  await stop();
  fs.rmSync(temp,{recursive:true,force:true});
 }
}

main().catch(error=>{console.error(error);process.exitCode=1});
