// Verify the original converted-document editing workflow in real Chromium.
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const {spawn,execFileSync}=require('node:child_process');
const {createHash,randomUUID}=require('node:crypto');
const {createServer}=require('node:http');
const {once}=require('node:events');
const {zipSync,strToU8}=require('fflate');
const {chromium}=require('playwright-core');

const binary=path.resolve(process.argv[2]||'cli/target/debug/sag');
const stage=fs.mkdtempSync('/tmp/sag-converted-browser-');
const data=path.join(stage,'data'),password=randomUUID();
const cli=(args,input)=>execFileSync(binary,['enterprise','--data-dir',data,...args],{input,encoding:'utf8',
  stdio:['pipe','pipe','pipe'],timeout:30000}).trim();
async function wait(fn,timeout=30000){const end=Date.now()+timeout;let last;while(Date.now()<end){
 try{last=await fn();if(last)return last}catch(error){last=error.message}await new Promise(r=>setTimeout(r,150))}throw Error('Timeout: '+String(last))}
async function port(){const server=createServer();server.listen(0,'127.0.0.1');await once(server,'listening');
 const n=server.address().port;await new Promise(resolve=>server.close(resolve));return n}
function docx(text){return Buffer.from(zipSync({
 '[Content_Types].xml':strToU8('<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>'),
 '_rels/.rels':strToU8('<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>'),
 'word/document.xml':strToU8(`<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>${text}</w:t></w:r></w:p></w:body></w:document>`)
}))}

async function main(){
 const tenant=cli(['init','--login','owner','--tenant','测试租户','--password-stdin'],password+'\n').split(' ').at(-1);
 cli(['add-user','--login','reader','--password-stdin'],password+'\n');
 const url='http://127.0.0.1:'+await port(),fd=fs.openSync(path.join(stage,'server.log'),'w',0o600);
 const app=spawn(binary,['enterprise','--data-dir',data,'serve','--port',new URL(url).port],{stdio:['ignore',fd,fd]});fs.closeSync(fd);
 let browser;
 try{
  await wait(()=>fetch(url).then(response=>response.ok));
  async function login(name){const response=await fetch(url+'/enterprise/login',{method:'POST',headers:{Origin:url,'Content-Type':'application/json'},
    body:JSON.stringify({login:name,password})});assert.equal(response.status,200);
   return {state:await response.json(),cookie:response.headers.get('set-cookie').split(';')[0]}}
  async function request(session,route,body,scoped=true){const headers={Cookie:session.cookie,Origin:url};
   if(scoped){headers['X-Sag-Tenant']=session.state.tenant_id;headers['X-Sag-Scope']=String(session.state.scope_version)}
   if(body!==undefined)headers['Content-Type']='application/json';const response=await fetch(url+'/enterprise/'+route,
     {method:body===undefined?'GET':'POST',headers,...(body===undefined?{}:{body:JSON.stringify(body)})});
   const value=await response.json();assert.equal(response.status,200,JSON.stringify(value));return value}
  const owner=await login('owner');owner.state=await request(owner,'switch',{tenant_id:tenant,scope_version:owner.state.scope_version},false);
  const folder=(await request(owner,'folder/create',{name:'验收资料',parent_id:null,operation_id:randomUUID()})).folder_id;
  const readerId=(await request(owner,'invite',{login:'reader'})).member_id;
  const reader=await login('reader');reader.state=await request(reader,'accept',{member_id:readerId},false);
  reader.state=await request(reader,'switch',{tenant_id:tenant,scope_version:reader.state.scope_version},false);
  const {acl_version}=await request(owner,'folder/permissions?folder_id='+folder);
  await request(owner,'folder/permissions',{folder_id:folder,custom:true,acl_version,grants:[
    {member_id:owner.state.member_id,level:3},{member_id:readerId,level:1}]});
  const original=docx('这是合成的原始内容。'),target={folder_id:folder,name:'原件.docx',operation_id:randomUUID()};
  const upload=await fetch(url+'/enterprise/upload?'+new URLSearchParams({target:JSON.stringify(target)}),{method:'POST',
    headers:{Cookie:owner.cookie,Origin:url,'X-Sag-Tenant':tenant,'X-Sag-Scope':String(owner.state.scope_version)},body:original});
  assert.equal(upload.status,200);const file=await upload.json();
  await wait(async()=>{const workspace=await request(owner,'workspace');return workspace.files.some(item=>item.id===file.id&&item.indexed)},90000);
  browser=await chromium.launch({...(process.env.CHROMIUM_PATH ? {executablePath:process.env.CHROMIUM_PATH} : {}),args:['--no-sandbox','--no-proxy-server']});
  async function pageFor(session){const context=await browser.newContext({locale:'zh-CN',viewport:{width:1280,height:900},reducedMotion:'reduce'});
   const [name,value]=session.cookie.split('=');await context.addCookies([{name,value,url}]);
   const page=await context.newPage();page.setDefaultTimeout(12000);await page.goto(url);return page}
  async function openFile(page){await page.getByRole('region',{name:'文件列表'}).getByRole('button',{name:'原件.docx',exact:true}).click();
   try{await page.locator('#rich-editor').waitFor()}catch(error){
    if(process.env.SAG_TEST_REPORT_DIR){await page.screenshot({path:path.join(process.env.SAG_TEST_REPORT_DIR,'converted-open-error.png')});
     fs.writeFileSync(path.join(process.env.SAG_TEST_REPORT_DIR,'converted-open-error.txt'),await page.locator('body').innerText())}
    throw error
   }}
  const page=await pageFor(owner);await openFile(page);
  await page.getByRole('button',{name:'编辑转换稿',exact:true}).click();
  const editor=page.locator('#rich-editor [contenteditable="true"]').first();
  await editor.fill('浏览器编辑后的合成内容 BrowserEdit958。');
  await page.getByRole('button',{name:'保存',exact:true}).click();
  await page.getByRole('status').filter({hasText:'文件已保存'}).first().waitFor();
  await wait(async()=>{const workspace=await request(owner,'workspace');return workspace.files.some(item=>item.id===file.id&&item.indexed)},90000);
  await page.getByTitle('返回文件夹',{exact:true}).click();
  await page.waitForFunction(()=>[...document.querySelectorAll('.simple-file-entry')].some(row=>
    row.textContent.includes('原件.docx')&&!row.classList.contains('unindexed')),null,{timeout:30000});
  await openFile(page);
  await page.locator('#rich-editor').getByText(/BrowserEdit958/).first().waitFor();
  if(process.env.SAG_TEST_REPORT_DIR)await page.screenshot({path:path.join(process.env.SAG_TEST_REPORT_DIR,'converted-editor.png')});
  assert.deepEqual(fs.readFileSync(path.join(data,'tenants',tenant,'web-library','验收资料','原件.docx')),original);
  const readerPage=await pageFor(reader);await openFile(readerPage);
  await readerPage.locator('#rich-editor').getByText(/BrowserEdit958/).first().waitFor();
  assert.equal(await readerPage.getByRole('button',{name:'编辑转换稿',exact:true}).count(),0);
  if(process.env.SAG_TEST_REPORT_DIR)fs.writeFileSync(path.join(process.env.SAG_TEST_REPORT_DIR,'browser-results.json'),JSON.stringify({
    candidate_sha256:createHash('sha256').update(fs.readFileSync(binary)).digest('hex'),source:'synthetic',
    checks:['原工作台编辑并保存转换稿','重新打开读回','原件未变化','只读成员不能编辑']},null,2)+'\n');
  console.log('PASS: 原工作台编辑转换稿、保存回读、原件保留及只读成员限制。');
 }finally{if(browser)await browser.close();if(app.exitCode===null){app.kill('SIGTERM');await once(app,'close')}
  fs.rmSync(stage,{recursive:true,force:true})}
}
main().catch(error=>{console.error(error.stack);process.exitCode=1});
