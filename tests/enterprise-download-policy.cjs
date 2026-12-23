// Uses only the disposable fixture and the two tenants in enterprise-figures-e2e.cjs.
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const {randomUUID}=require('node:crypto');
const {execFileSync}=require('node:child_process');

module.exports=async({browser,origin,password,owner,reader,other,member,tenant,folder,picture,source,png,
  marker,route,sign,good,waitFor,gates,data,restart})=>{
 const policy='download-policy';
 const read=()=>good(owner.request(policy));
 const update=async value=>good(owner.request(policy,{...await read(),restrict_original_downloads:value}));
 const get=(user,file,rev='')=>fetch(origin+'/enterprise/file/download?file_id='+file.id+rev,
   {headers:user.headers(),signal:AbortSignal.timeout(18000)});
 const check=async(user,file,status,bytes,rev)=>{
   const response=await get(user,file,rev);
   assert.equal(response.status,status,file.name);
   if(status===200)assert.deepEqual(Buffer.from(await response.arrayBuffer()),bytes);
   else {
     assert(!response.headers.has('content-disposition'));
     assert((await response.json()).error);
   }
 };
 async function grant(id,level,all=0){
   const snapshot=await good(owner.request('folder/permissions?folder_id='+id));
   const grants=[{member_id:owner.state.member_id,level:3}];
   if(level)grants.push({member_id:member,level});
   if(all)grants.push({member_id:null,level:all});
   await good(owner.request('folder/permissions',{folder_id:id,custom:true,grants,acl_version:snapshot.acl_version}));
 }
 const colleague=await sign('manager');
 const adminId=(await good(owner.request('invite',{login:'manager'}))).member_id;
 colleague.state=await good(colleague.request('accept',{member_id:adminId},false));
 await colleague.select(tenant);
 const {acl_version}=(await good(owner.request('members'))).find(row=>row.id===adminId);
 await good(owner.request('member',{member_id:adminId,action:'admin',acl_version}));
 assert.equal((await colleague.request(policy)).status,403,'department role alone must not grant configuration');
 const permissions=await good(owner.request('folder/permissions?folder_id='+folder));
 await good(owner.request('folder/permissions',{folder_id:folder,custom:true,
   acl_version:permissions.acl_version,grants:[
     {member_id:owner.state.member_id,level:3},{member_id:member,level:1},{member_id:adminId,level:3}]}));
 const initial=await read();
 assert.equal(initial.restrict_original_downloads,false);
 assert.deepEqual(await good(colleague.request(policy)),initial);
 assert.equal((await reader.request(policy)).status,403);
 assert.equal((await reader.request(policy,initial)).status,403);
 for(const bad of [{},{restrict_original_downloads:true},{...initial,acl_version:0},
      {...initial,restrict_original_downloads:1},{...initial,tenant_id:other.state.tenant_id}]){
   assert.equal((await owner.request(policy,bad)).status,400);
 }
 assert.deepEqual(await update(false),initial);
 const race=await Promise.all([owner,colleague].map(session=>session.request(policy,{...initial,restrict_original_downloads:true})));
 assert.deepEqual(race.map(r=>r.status).sort(),[200,409]);
 const actor=race[0].status===200?owner.state.member_id:adminId;
 const saved=await read();
 assert.deepEqual(saved,{acl_version:initial.acl_version+1,restrict_original_downloads:true});
 assert.deepEqual(await update(true),saved);
 assert.equal((await colleague.request(policy,initial)).status,409);
 assert.equal((await good(other.request(policy))).restrict_original_downloads,false);
 const foreignDir=(await good(other.request('folder/create',{name:'合成资料',parent_id:null,operation_id:randomUUID()}))).folder_id;
 const foreign=await other.upload(foreignDir,'report.md','OtherTenantX');
 await check(reader,foreign,404);await check(other,foreign,200,Buffer.from('OtherTenantX'));
 const meta=await good(reader.request('workspace'));
 assert.equal(meta.folders.find(row=>row.id===folder).can_download_original,false);
 assert.equal((await good(reader.request('folders'))).find(row=>row.id===folder).can_download_original,false);
 const preview=await good(reader.request('file/preview?file_id='+source.id+'&revision='+source.revision));
 assert(preview.body.includes(marker));
 assert.equal((await reader.request('file/preview?file_id='+source.id+'&indexed_sha256=outdated')).status,409);
 await check(reader,picture,403);
 await check(reader,source,403,null,'&revision='+source.revision);
 await check(owner,picture,200,png);
 await check(owner,picture,409,null,'&revision=0');
 assert.equal((await reader.request(route)).status,404);
 assert.deepEqual(Buffer.from((await good(owner.request(route))).data_url.split(',')[1],'base64'),png);
 const child=(await good(owner.request('folder/create',{name:'子目录',parent_id:folder,operation_id:randomUUID()}))).folder_id;
 const chart=await owner.upload(child,'chart.png',png);
 await check(reader,chart,403);
 await grant(child,2,1);await check(reader,chart,200,png);
 await grant(child,1,2);await check(reader,chart,200,png);
 await grant(child,0);await check(reader,chart,404);
 await grant(folder,2);
 assert.equal((await colleague.request(policy)).status,403);
 assert.equal((await colleague.request(policy,saved)).status,403);
 assert.equal((await reader.request(route)).status,200);
 await check(reader,picture,200,png);
 await grant(folder,1);
 assert.equal((await reader.request(route)).status,404);
 const audits=JSON.parse(execFileSync('python3',['-c',`import sqlite3,json,sys
db=sqlite3.connect(sys.argv[1])
print(json.dumps(db.execute("SELECT tenant_id,actor_id,resource_id FROM audit_logs WHERE result='ok' AND action='original_download_policy_changed'").fetchall()))`,path.join(data,'control.sqlite')],{encoding:'utf8'}));
 assert.deepEqual(audits,[[tenant,actor,'off_to_on']]);
 await update(false);await check(reader,picture,200,png);
 console.log('PASS policy default, owner and administrator simultaneous saves, administrator configuration revoked, no-op audit, scopes, inheritance, grants, originals, previews, figures');
 if(!gates)await exerciseBrowser({browser,origin,password,tenant,owner,folder,check,reader,picture,png,waitFor,
   grant,restart,otherTenant:other.state.tenant_id,sign,good,route});
 if(gates){
   const prefix=Buffer.alloc(65536,97);
   const file=await owner.upload(folder,'stream.txt',Buffer.concat([prefix,Buffer.alloc(131072,98)]));
   const mark=ext=>path.join(gates,file.id+'.'+ext);
   const pause=async (change,status=403)=>{
     fs.writeFileSync(mark('arm'),'');
     const r=await get(reader,file);
     assert.equal(r.status,200);
     assert.equal(r.headers.get('content-length'),'196608');
     const chunks=[];
     const recv=(async()=>{for await(const part of r.body)chunks.push(part)})().then(()=>false,()=>true);
     try{
       await waitFor(()=>fs.existsSync(mark('ready'))&&Buffer.concat(chunks).length===prefix.length,12000);
       await change();
     }finally{fs.writeFileSync(mark('release'),'')}
     assert(await recv);assert.deepEqual(Buffer.concat(chunks),prefix);
     for(const ext of ['arm','ready','release'])fs.rmSync(mark(ext),{force:true});
     await check(reader,file,status);
   };
   await pause(()=>update(true));
   await grant(folder,2);
   await pause(()=>grant(folder,1));
   await update(false);
   // A member switching to a different department loses the first stream even when both allow downloads.
   const invitation=await good(other.request('invite',{login:'reader'}));
   reader.state=await good(reader.request('accept',{member_id:invitation.member_id},false));
   if(reader.state.tenant_id!==tenant)await reader.select(tenant);
   await pause(()=>reader.select(other.state.tenant_id),404);
   await reader.select(tenant);
   console.log('PASS three separate 64KiB stops on policy change, editor demotion and department switch');
 }
};

async function exerciseBrowser({browser,origin,password,tenant,owner,folder,check,reader,picture,png,waitFor,
 grant,restart,otherTenant,sign,good,route}) {
 const button=(page,name)=>page.getByRole('button',{name,exact:true});
 const login=async user=>{
   const page=await browser.newPage({locale:'zh-CN',viewport:{width:1280,height:840},acceptDownloads:true});
   page.setDefaultTimeout(10000);
   await page.goto(origin);
   await page.locator('#enterprise-user').fill(user);
   await page.locator('#enterprise-password').fill(password);
   await page.locator('.login-card button.primary').click();
   await page.locator('#enterprise-tenant').selectOption(tenant);
   await button(page,'企业管理').waitFor();
   return page;
 };
 const bytes=Buffer.from('春季调研在青竹会议室举行。\r\n');
 const sample=await owner.upload(folder,'会议.txt',bytes);
 await waitFor(async()=> (await owner.request('workspace')).value.files.some(f=>f.id===sample.id&&f.indexed));
 let admin=await login('owner'),employee=await login('reader');
 const folderButton=()=>button(employee.locator('#workspace-sidebar'),'合成资料');
 const file=name=>button(employee.getByRole('region',{name:'文件列表'}),name);
 await folderButton().click();
 await file('会议.txt').click();
 const download=button(employee,'下载原件');
 const [save]=await Promise.all([employee.waitForEvent('download'),download.click()]);
 assert.deepEqual(fs.readFileSync(await save.path()),bytes);
 await button(admin,'企业管理').click();
 await button(admin.locator('nav.settings-nav'),'目录授权').click();
 const toggle=()=>admin.getByRole('switch',{name:'仅编辑及以上可下载原件'});
 await toggle().waitFor();assert.equal(await toggle().getAttribute('aria-checked'),'false');
 await admin.setViewportSize({width:390,height:844});
 assert(await admin.locator('.management,.settings-content,.setting-row').evaluateAll(
   els=>els.every(el=>el.scrollWidth<=el.clientWidth+1)));
 async function set(value){
   const [saved]=await Promise.all([admin.waitForResponse(r=>r.url().endsWith('/enterprise/download-policy')&&r.request().method()==='POST'),toggle().click()]);
   assert.equal(saved.status(),200);
   assert.equal((await saved.json()).restrict_original_downloads,value);
   await waitFor(async()=>await toggle().getAttribute('aria-checked')===String(value),5000);
 }
 await set(true);
 await download.waitFor({state:'hidden'});
 await check(reader,picture,403);
 const requests=[];
 employee.on('request',r=>{if(r.url().includes('/file/download?'))requests.push(r.url())});
 await folderButton().click();
 await file('会议.txt').click();
 await employee.locator('.readonly-document').getByText('春季调研在青竹会议室举行。',{exact:false}).first().waitFor();
 assert.equal(await download.count(),0);
 await employee.locator('.readonly-document button').first().click();
 await file('chart.png').click();
 await employee.getByText('当前权限无法预览原图。',{exact:false}).first().waitFor();
 assert.deepEqual(requests,[]);
 // Open the same document in fresh sessions at both higher permission levels.
 for(const level of [2,3]){
   await grant(folder,level);
   const page=await login('reader');
   await button(page.locator('#workspace-sidebar'),'合成资料').click();
   await button(page.getByRole('region',{name:'文件列表'}),'会议.txt').click();
   const [saved]=await Promise.all([page.waitForEvent('download'),button(page,'下载原件').click()]);
   assert.deepEqual(fs.readFileSync(await saved.path()),bytes);
   await page.close();
 }
 await grant(folder,1);
 await admin.close();await employee.close();
 await restart();
 const again=await sign('owner');await again.select(tenant);
 assert.equal((await good(again.request('download-policy'))).restrict_original_downloads,true);
 const signed=await sign('reader');await signed.select(tenant);
 await check(signed,picture,403);assert.equal((await signed.request(route)).status,404);
 const switched=await login('owner');
 await button(switched,'切换租户').click();
 await switched.locator('#enterprise-tenant').selectOption(otherTenant);
 await switched.locator('.tenant-switch').filter({hasText:'合成租户乙'}).waitFor();
 await button(switched,'企业管理').click();
 await button(switched.locator('nav.settings-nav'),'目录授权').click();
 assert.equal(await switched.getByRole('switch',{name:'仅编辑及以上可下载原件'}).getAttribute('aria-checked'),'false');
 await switched.close();
 console.log('PASS editor and manager browser saves, restart, fresh reader, old image reference denied and separate department switch');
 admin=await login('owner');
 await button(admin,'企业管理').click();
 await button(admin.locator('nav.settings-nav'),'目录授权').click();
 assert.equal(await toggle().getAttribute('aria-checked'),'true');
 await set(false);await check(signed,picture,200,png);
 employee=await login('reader');
 await folderButton().click();await file('会议.txt').click();
 const [restored]=await Promise.all([employee.waitForEvent('download'),button(employee,'下载原件').click()]);
 assert.deepEqual(fs.readFileSync(await restored.path()),bytes);
 await employee.close();await admin.close();
 console.log('PASS Chromium 390px policy switch and open reader window, read-only TXT, PNG preview makes no download request, re-enable');
}
