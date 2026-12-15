const fs=require('node:fs');
const os=require('node:os');
const path=require('node:path');
const {randomUUID,createHash}=require('node:crypto');
const {spawn,execFileSync}=require('node:child_process');
const {once}=require('node:events');
const {createServer}=require('node:http');
const assert=require('node:assert/strict');
const pause=ms=>new Promise(r=>setTimeout(r,ms));
const test=fs.mkdtempSync(path.join(os.tmpdir(),'sag-enterprise-contracts-'));
const root=path.join(test,'data');
const app=path.resolve(process.env.SAG_TEST_BINARY||'src-tauri/bin/development/sag');
const secret=randomUUID();
const beta=randomUUID();
const checks=[];
const timeline=[];
const record=(code,description)=>{checks.push([code,description]);console.log(code,description);};
const photo=fs.readFileSync(path.join(process.cwd(),'core','assets','image-probe.png'));
function cli(args,stdin){return execFileSync(app,['enterprise','--data-dir',root,...args],{encoding:'utf8',input:stdin,timeout:20000,stdio:['pipe','pipe','pipe']}).trim();}
async function bind(server){server.listen(0,'127.0.0.1');await once(server,'listening');return server.address().port;}
async function deadline(callback,ms=12000){const end=Date.now()+ms;let last;while(Date.now()<end){try{last=await callback();if(last)return last;}catch(error){last=error.message;}await pause(100);}throw new Error('timed out: '+String(last));}
const hash=s=>createHash('sha256').update(s).digest('hex');
const modelEvents=[];
const model=createServer(async (req,res)=>{
  try{
    const parts=[];for await(const portion of req)parts.push(portion);
    const data=JSON.parse(Buffer.concat(parts));
    const messages=data.messages||[];
    const last=messages.at(-1);
    const toolOnly=messages.filter(m=>m.role==='tool');
    const user=messages.filter(m=>m.role==='user').map(m=>String(m.content)).join(' ');
    const variant=user.includes('撤权前置')?'before':user.includes('撤权流式')?'after':'success';
    const hadSource=toolOnly.some(m=>m.content.includes('允许标记'));
    if(!hadSource) assert(data.tools?.some(t=>t.function.name==='sag2_grep'),'no Jev: grep must be available');
    if(variant==='success'&&toolOnly.length&&!hadSource) assert(toolOnly.some(m=>m.content.includes('检索评分服务不可用')));
    const item={variant,kind:hadSource?'evidence':'question',time:Date.now(),requestPath:req.url,toolEvidence:toolOnly.map(m=>m.content)};
    if(hadSource) {
      assert(item.toolEvidence.some(s=>s.includes('允许标记')),'authorized evidence must reach the answer model');
      assert(!item.toolEvidence.some(s=>s.includes('DENIED_SENTINEL') || s.includes(root)),'tool output exposes denied data or server path');
    }
    modelEvents.push(item);
    res.writeHead(200,{'Content-Type':'text/event-stream','Cache-Control':'no-cache'});
    const frame=(delta,finish_reason=null)=>res.write('data: '+JSON.stringify({choices:[{index:0,delta,finish_reason}]})+'\n\n');
    if(variant==='before'&&!hadSource)await pause(1200);
    if(res.destroyed)return;
    if(!hadSource){
      const unavailable=variant==='success'&&!toolOnly.length;
      frame({role:'assistant',tool_calls:[{index:0,id:unavailable?'call_search':'call_grep',type:'function',function:{name:unavailable?'sag2_search':'sag2_grep',arguments:JSON.stringify(unavailable?{query:'验证标记'}:{query:'验证标记',length:15})}}]},'tool_calls');
      res.end('data: [DONE]\n\n');
    }else{
      frame({role:'assistant',content:'允许标记 [1]'});
      if(variant==='after')await pause(1400);
      if(res.destroyed)return;
      frame({content:variant==='after'?' 此段应被取消':'。'},'stop');
      res.end('data: [DONE]\n\n');
    }
  }catch(error){modelEvents.push({fixture_error:error.message});if(!res.headersSent)res.writeHead(500);res.end();}
});
let web,url;
async function start(port) {
 const fd=fs.openSync(path.join(test,'service.log'),'a',0o600);
 web=spawn(app,['enterprise','--data-dir',root,'serve','--port',String(port)],{stdio:['ignore',fd,fd]});
 fs.closeSync(fd);
 url='http://127.0.0.1:'+port;
 await deadline(async()=> (await fetch(url)).ok);
}
async function stop(){if(web?.exitCode===null){web.kill('SIGTERM');await once(web,'close');}}
class Session {
 constructor(cookie,state){this.cookie=cookie;this.state=state;}
 headers(scoped=true){return {Cookie:this.cookie, Origin:url, ...(scoped?{'X-Sag-Tenant':this.state.tenant_id||'', 'X-Sag-Scope':String(this.state.scope_version)}:{})};}
 async request(route,input,withScope=true){
   const headers=this.headers(withScope);
   if(input!==undefined)headers['Content-Type']='application/json';
   const res=await fetch(url+'/enterprise/'+route,{method:input===undefined?'GET':'POST',headers,body:input===undefined?undefined:JSON.stringify(input)});
   return {status:res.status,value:await res.json()};
 }
 async select(tenant){
   const result=await this.request('switch',{tenant_id:tenant,scope_version:this.state.scope_version},false);
   if(result.status===200)this.state=result.value;
   return result;
 }
 async upload(folder_id,name,content,operation_id=randomUUID(),replace,expected=200){
   const params=new URLSearchParams({target:JSON.stringify({folder_id,name,operation_id,replace})});
   const res=await fetch(url+'/enterprise/upload?'+params,{method:'POST',headers:this.headers(),body:content});
   const value=await res.json();assert.equal(res.status,expected,JSON.stringify(value));return value;
 }
 async stream(question,conversation_id){
   const res=await fetch(url+'/enterprise/ask',{method:'POST',headers:{...this.headers(),'Content-Type':'application/json'},body:JSON.stringify({question,conversation_id})});
   const id=res.headers.get('x-request-id');
   const events=[];
   const finished=(async()=>{
     const decoder=new TextDecoder();let pending='';
     for await(const data of res.body){
       pending+=decoder.decode(data,{stream:true}); const lines=pending.split('\n');pending=lines.pop();
       for(const line of lines){ if(line.trim())events.push({time:Date.now(),value:JSON.parse(line)}); }
     }
   })();
   return {id,events,finished,status:res.status};
 }
}
async function sign(login){
 const res=await fetch(url+'/enterprise/login',{method:'POST',headers:{Origin:url,'Content-Type':'application/json'},body:JSON.stringify({login,password:secret})});
 const state=await res.json();assert.equal(res.status,200,JSON.stringify(state));
 return new Session(res.headers.get('set-cookie').split(';')[0],state);
}
async function good(promise,code=200){const r=await promise;assert.equal(r.status,code,JSON.stringify(r.value));return r.value;}
function folder(session,name,parent_id=null,operation_id=randomUUID(),manager_id){return good(session.request('folder/create',{name,parent_id,operation_id,manager_id})).then(r=>r.folder_id);}
function grant(session,folder_id,custom,grants){return session.request('folder/permissions',{folder_id,custom,grants});}
function alias(route,key,value){return route+'?'+new URLSearchParams({[key]:value});}
(async()=>{
 const firstArgs=['init','--login','owner','--tenant','甲村','--password-stdin'];
 const alpha=cli(firstArgs,secret+'\n').split(' ').at(-1);assert.equal(cli(firstArgs,secret+'\n').split(' ').at(-1),alpha);
 for(const login of ['reader','helper'])cli(['add-user','--login',login,'--password-stdin'],secret+'\n');
 cli(['add-tenant','--tenant-id',beta,'--tenant','乙村','--owner','owner']);
 const modelPort=await bind(model);
 cli(['configure-model','--tenant-id',alpha,'--kind','answer','--url','http://127.0.0.1:'+modelPort+'/v1','--model','fixture-answer','--key-stdin'],secret+'\n');
 const temporary=createServer();const port=await bind(temporary);temporary.close();
 await start(port);
 const owner=await sign('owner');const reader=await sign('reader');const helper=await sign('helper');
 assert.deepEqual(owner.state.memberships.map(x=>x.role),['owner','owner']);
 await good(owner.select(alpha));
 const mem=(await good(owner.request('invite',{login:'reader'}))).member_id;
 const helperId=(await good(owner.request('invite',{login:'helper'}))).member_id;
 await good(helper.request('accept',{member_id:mem},false),404);
 await good(reader.select(alpha),403);
 reader.state=await good(reader.request('accept',{member_id:mem},false));
 helper.state=await good(helper.request('accept',{member_id:helperId},false));
 await good(reader.select(alpha));await good(helper.select(alpha));
 await good(owner.request('member',{member_id:helperId,action:'admin'}));
 assert.equal((await good(helper.request('session',undefined,false))).memberships[0].role,'admin');
 record('C01','开通重试保留 ID，邀请只由本人确认，随后可指派管理员');
 const ares=await folder(owner,'项目同名');
 const bowner=await sign('owner');await good(bowner.select(beta));
 const bres=await folder(bowner,'项目同名');assert.notEqual(ares,bres);
 const bmem=(await good(bowner.request('invite',{login:'reader'}))).member_id;
 await good(reader.request('accept',{member_id:bmem},false));
 const bReader=await sign('reader');await good(bReader.select(beta));
 await good(bowner.request('member',{member_id:bmem,action:'admin'}));
 assert.equal((await good(bReader.request('session',undefined,false))).memberships.find(m=>m.tenant_id===beta).role,'admin');
 assert.deepEqual(await good(helper.request('folders')),[]);
 await good(bReader.request(alias('files','folder_id',ares)),404);
 const child=await folder(owner,'独立子目录',ares);const empty=await folder(owner,'验证标记空目录',child);
 await good(grant(owner,child,true,[{member_id:helperId,level:3},{member_id:mem,level:1}]));
 const visible=await good(reader.request('folders'));assert(!visible.some(f=>f.id===ares));
 assert(visible.some(f=>f.id===child&&f.parent_id===null));assert(visible.some(f=>f.id===empty));
 await good(owner.request('folder/delete',{folder_id:ares}),404);
 await good(grant(helper,child,false,[]));
 assert.deepEqual(await good(reader.request('folders')),[]);
 await good(grant(owner,child,true,[{member_id:owner.state.member_id,level:3}]));
 assert.deepEqual(await good(reader.request('folders')),[]);
 await good(grant(owner,child,true,[{member_id:owner.state.member_id,level:3},{member_id:mem,level:1}]));
 record('C03','同名项目分库，独立子目录可直达，管理员不默认读资料，跨子目录删除拒绝，旧授权不会复活');
 const op=randomUUID(),content='# 验证标记\n允许标记是 97。\n';
 const original=await owner.upload(child,'验证标记.md',content,op);
 assert.equal((await owner.upload(child,'验证标记.md',content,op)).id,original.id);
 await owner.upload(child,'验证标记.md','changed contents',op,undefined,409);
 await owner.upload(child,'验证标记.md',content,randomUUID(),undefined,409);
 const unpublished=await owner.upload(child,'验证标记未知.unknown','unindexed');
 await owner.upload(ares,'验证标记应隔离.md','# 验证标记\nDENIED_SENTINEL\n');
 const disk=path.join(root,'tenants',alpha,'web-library','项目同名','独立子目录','验证标记.md');
 assert.equal(hash(fs.readFileSync(disk)),hash(content));
 await deadline(async()=> (await good(owner.request(alias('files','folder_id',child)))).some(f=>f.id===original.id&&f.indexed));
 const search=(session,mode)=>good(session.request('search',{query:'验证标记',mode}));
 const names=await search(reader,'name');const fast=await search(reader,'quick');
 assert.equal(names.pagination.total,3); assert.equal(fast.pagination.total,3);
 for(const result of [names,fast]){
   const encoded=JSON.stringify(result);assert(encoded.includes(empty));assert(encoded.includes(unpublished.id));assert(!encoded.includes('应隔离')&&!encoded.includes(root));
 }
 await good(reader.request(alias('file/preview','file_id',original.id)));
 await good(reader.request(alias('file/preview','file_id',(await good(owner.request(alias('files','folder_id',ares))))[0].id)),404);
 record('C05','读权限过滤名称、正文、合并、计数与预览，包含可读空目录和未索引文件');
 const reindex={file_id:original.id,revision:original.revision,action:'reindex'};
 await good(reader.request('file/action',reindex),404);
 await good(owner.request('file/action',{...reindex,revision:original.revision+1}),409);
 await good(owner.request('file/action',reindex));
 assert.equal(hash(fs.readFileSync(disk)),hash(content));
 await deadline(async()=> (await good(owner.request(alias('files','folder_id',child))))
   .some(f=>f.id===original.id&&f.revision===original.revision&&f.indexed));
 record('C05a','单文件重建要求写入权限和有效版本，原件与版本保留');
 await good(owner.request('file/action',{file_id:original.id,action:'remove'}));
 assert(fs.existsSync(disk));assert(!(await search(reader,'name')).hits.some(h=>h.resource_id===original.id));
 await good(reader.request(alias('file/preview','file_id',original.id)),404);
 await good(owner.request('file/action',{file_id:original.id,action:'restore'}));
 const replacement=await owner.upload(child,'验证标记.md',content+'补充。',randomUUID(),{file_id:original.id,revision:1});
 assert.equal(replacement.id,original.id);assert.equal(replacement.revision,2);
 assert.equal(hash(fs.readFileSync(disk)),hash(content+'补充。'));
 await owner.upload(child,'验证标记.md',content,randomUUID(),{file_id:original.id,revision:1},409);
 await good(reader.request(alias('file/preview','file_id',original.id)+'&revision=1'),409);
 await deadline(async()=> (await good(owner.request(alias('files','folder_id',child)))).some(f=>f.id===original.id&&f.indexed));
 await stop();
 const interrupted=randomUUID();
 const stagedFile=path.join(path.dirname(disk),'staged-revision');
 const backupFile=path.join(root,'tenants',alpha,'.staging',owner.state.member_id+'-'+interrupted+'.backup');
 fs.linkSync(disk,backupFile);fs.writeFileSync(stagedFile,'interrupted third revision');fs.renameSync(stagedFile,disk);
 execFileSync('python',['-c','import sqlite3,sys; d=sqlite3.connect(sys.argv[1]); d.execute("insert into managed_operations values(?,?,?,?,3)",(sys.argv[2],sys.argv[3],sys.argv[4],"interrupted-replacement")); d.commit()',path.join(root,'tenants',alpha,'sag.sqlite'),owner.state.member_id,interrupted,original.id]);
 await start(port);
 await good(reader.request(alias('files','folder_id',child)));
 assert(!fs.existsSync(backupFile));assert.equal(hash(fs.readFileSync(disk)),hash(content+'补充。'));
 assert.equal((await good(reader.request(alias('files','folder_id',child)))).find(f=>f.id===original.id).revision,2);
 record('C04','上传重试与冲突通过，换版断点重启后恢复旧 SHA 和修订，移除与恢复沿用文件 ID');
 const draft=await good(reader.request('draft',{question:'只有成员本人看到的草稿',images:[]}));
 assert.equal((await good(owner.request('draft'))).question,'');
 assert.equal((await good(reader.request('draft'))).question,draft.question);
 const asset=await fetch(url+'/enterprise/attachment?name=sample.png',{method:'POST',headers:reader.headers(),body:photo});
 assert.equal(asset.status,200);const id=(await asset.json()).id;
 assert((await good(reader.request(alias('attachment','image_id',id)))).data_url.startsWith('data:image/'));
 await good(owner.request(alias('attachment','image_id',id)),404);
 const fine=await reader.stream('正常问题 验证标记');await fine.finished;
 const answer=fine.events.find(f=>f.value.type==='complete')?.value.value;
 assert.equal(answer.turn.answer,'允许标记 [1]。');assert.equal(answer.turn.citations[0].file_id,original.id);
 await good(reader.request(alias('chat','conversation_id',answer.conversation_id)));
 await good(owner.request(alias('chat','conversation_id',answer.conversation_id)),404);
 record('C05','无 Jev 的真实服务用内置匹配工具完成引用问答，缓存和成员草稿照片相互隔离');
 const before=await reader.stream('撤权前置 验证标记');
 const admitted=await deadline(()=>modelEvents.find(x=>x.variant==='before'&&x.kind==='question'));
 await good(grant(owner,child,true,[{member_id:owner.state.member_id,level:3}]));
 timeline.push({stage:'before_evidence',request:before.id,model_question_at:admitted.time,revoked_at:Date.now()});
 await before.finished;assert(before.events.every(f=>f.value.type!=='complete'));
 await good(reader.request(alias('chat','conversation_id',answer.conversation_id)),404);
 await good(reader.request(alias('file/download','file_id',original.id)),404);
 assert(!modelEvents.some(x=>x.variant==='before'&&x.kind==='evidence'));
 await good(grant(owner,child,true,[{member_id:owner.state.member_id,level:3},{member_id:mem,level:1}]));
 const after=await reader.stream('撤权流式 验证标记');
 const evidence=await deadline(()=>modelEvents.find(x=>x.variant==='after'&&x.kind==='evidence'));
 await deadline(()=>after.events.find(f=>f.value.type==='append'&&f.value.text.includes('允许标记')));
 await good(grant(owner,child,true,[{member_id:owner.state.member_id,level:3}]));
 timeline.push({stage:'after_stream',request:after.id,model_evidence_at:evidence.time,revoked_at:Date.now(),frames:after.events});
 await after.finished;
 assert(!after.events.some(f=>f.value.type==='complete'||JSON.stringify(f.value).includes('此段应被取消')));
 const afterChats=await good(reader.request('chats'));assert.equal(afterChats.length,0);
 record('C06','撤权后阻止模型接收新增证据，取消已有流并清除历史入口；按请求 ID 保留时点');
 const retainedMember=reader.state.member_id;
 await good(owner.request('member',{member_id:retainedMember,action:'remove'}));
 await good(reader.request('folders'),409);
 await good(bReader.request('folders'));
 const again=(await good(owner.request('invite',{login:'reader'}))).member_id;
 assert.notEqual(again,retainedMember);
 reader.state=await good(reader.request('accept',{member_id:again},false));
 await good(reader.select(alpha));assert.deepEqual(await good(reader.request('folders')),[]);
 assert.equal((await good(reader.request('draft'))).question,'');
 await good(reader.request(alias('attachment','image_id',id)),404);
 record('C02','甲村退租拒绝旧页但乙村仍可用，再入新成员 ID，原授权、草稿和照片不复用');
 await good(owner.request('file/action',{file_id:original.id,action:'delete'}));
 assert(!fs.existsSync(disk));
 await good(owner.request(alias('file/preview','file_id',original.id)),404);
 const newFile=await owner.upload(child,'验证标记.md','重新上传的资料');
 assert.notEqual(newFile.id,original.id); assert.equal(newFile.revision,1); assert(fs.existsSync(disk));
 record('C04','删除原件立即阻断读取并清除磁盘原件，同名新上传分配新 ID');
 await good(owner.request('member',{member_id:helperId,action:'owner'}));
 assert.equal((await good(helper.request('session',undefined,false))).memberships.find(x=>x.tenant_id===alpha).role,'owner');
 const paused=cli(['freeze','--login','helper']);assert(paused.includes(alpha));
 await good(helper.request('session',undefined,false),401);
 await good(owner.select(alpha),409);
 owner.state=await good(owner.request('session',undefined,false));
 await good(owner.select(alpha),403);
 assert((await good(bowner.request('session',undefined,false))).memberships.some(x=>x.tenant_id===beta));
 cli(['recover','--tenant-id',alpha,'--owner','owner']);
 const clean=await sign('owner');await good(clean.select(alpha));
 record('C01','正常所有权交接，冻结唯一所有者暂停单村，部署者交接后恢复');
 assert(!modelEvents.some(x=>x.fixture_error),JSON.stringify(modelEvents.filter(x=>x.fixture_error)));
})().then(()=>{
 if(process.env.SAG_TEST_REPORT)fs.writeFileSync(process.env.SAG_TEST_REPORT,JSON.stringify({
  candidate_sha256:hash(fs.readFileSync(app)),source:'synthetic',model:'local fixture',checks,
  cleanup:'temporary instance removed'},null,2)+'\n');
})
.catch(error=>{console.error(error.stack);process.exitCode=1;})
.finally(async()=>{await stop();await new Promise(resolve=>model.close(resolve));
 fs.rmSync(test,{recursive:true,force:true});});
