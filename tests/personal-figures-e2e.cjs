// Verify personal Web answers with synthetic Markdown, a local image and a local model fixture.
const assert=require('node:assert/strict');
const fs=require('node:fs');
const os=require('node:os');
const path=require('node:path');
const {spawnSync}=require('node:child_process');
const {createHash,randomUUID}=require('node:crypto');
const {createServer}=require('node:http');
const {once}=require('node:events');
const {chromium}=require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');
const binary=path.resolve(process.argv[2]||'cli/target/debug/sag');
const stage=fs.mkdtempSync(path.join(os.tmpdir(),'sag-personal-figure-'));
const data=path.join(stage,'data'),docs=path.join(stage,'docs');
const marker='FigureMarker97',question=`${marker} 有何变化？`;
const png=Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aOZsAAAAASUVORK5CYII=','base64');
const env={...process.env,SAG_DATA_DIR:data,SAG_DESKTOP_DATA_DIR:data,XDG_CONFIG_HOME:path.join(stage,'config'),APPDATA:path.join(stage,'config')};
const cli=(...args)=>{const result=spawnSync(binary,args,{env,encoding:'utf8',timeout:90000});assert.equal(result.status,0,result.stderr);return result.stdout.trim()};
async function freePort(){const server=createServer();server.listen(0,'127.0.0.1');await once(server,'listening');const port=server.address().port;await new Promise(resolve=>server.close(resolve));return port}
async function waitFor(fn,timeout=60000){const until=Date.now()+timeout;let last;while(Date.now()<until){try{last=await fn();if(last)return last}catch(error){last=error.message}await new Promise(resolve=>setTimeout(resolve,150))}throw Error('timeout: '+String(last))}
let browser,started=false;
const modelInputs=[];
const model=createServer(async(request,response)=>{
 try{const chunks=[];for await(const chunk of request)chunks.push(chunk);const input=JSON.parse(Buffer.concat(chunks));
  const tools=input.messages.filter(message=>message.role==='tool');modelInputs.push(tools.map(message=>String(message.content)));
  response.writeHead(200,{'Content-Type':'text/event-stream','Cache-Control':'no-cache'});
  const frame=(delta,finish_reason=null)=>response.write('data: '+JSON.stringify({choices:[{index:0,delta,finish_reason}]})+'\n\n');
  if(!tools.length)frame({role:'assistant',tool_calls:[{index:0,id:'find-evidence',type:'function',function:{name:'sag2_grep',arguments:JSON.stringify({query:marker,length:15})}}]},'tool_calls');
  else{assert(tools.some(item=>String(item.content).includes(marker)));frame({role:'assistant',content:`${marker} 逐步增长。[1]`},'stop')}
  response.end('data: [DONE]\n\n');
 }catch(error){if(!response.headersSent)response.writeHead(500);response.end(String(error))}
});
(async()=>{
 fs.mkdirSync(docs,{recursive:true});
 const source=path.join(docs,'report.md'),image=path.join(docs,'chart.png');
 const markdown=`# 合成报告\n\n${marker} 逐步增长。 ![趋势图](chart.png)\n`;
 fs.writeFileSync(source,markdown);fs.writeFileSync(image,png);
 model.listen(0,'127.0.0.1');await once(model,'listening');
 cli('add',docs,'--types','md');
 const port=await freePort(),origin=`http://127.0.0.1:${port}`;
 cli('api','web','start','--host','127.0.0.1','--port',String(port));started=true;
 cli('api','web','access-code','on');const code=cli('api','web','code');
 const headers={Authorization:`Bearer ${code}`,Origin:origin,'X-Sag-Tab':randomUUID()};
 await waitFor(()=>fetch(origin).then(response=>response.ok));
 async function web(operation,args){const response=await fetch(origin+'/web/operation',{method:'POST',headers:{...headers,'Content-Type':'application/json'},body:JSON.stringify({operation,...(args?{args}:{})})});
  const text=await response.text();assert.equal(response.status,200,text);return text?JSON.parse(text):null;}
 const settings=await web('get_settings');
 settings.answer.url=`http://127.0.0.1:${model.address().port}/v1`;settings.answer.model='fixture-answer';settings.answer.models=['fixture-answer'];
 await web('save_settings',{settings,answer_key:'fixture-key',jev_key:'',mcp_credentials:{}});
 const result=await web('run_query',{query:{id:randomUUID(),kind:'ask',question,scope:[],references:[],model:'fixture-answer',conversation_id:null,replace_from:null,page:null,images:[]}});
 const turn=result.conversation?.messages?.at(-1);assert(turn,JSON.stringify(result));
 const candidate=turn.evidence.find(item=>item.figures?.length);assert(candidate,JSON.stringify(turn.evidence));
 assert(modelInputs.some(tools=>tools.some(text=>text.includes(marker))));
 assert(modelInputs.every(tools=>tools.every(text=>!text.includes('chart.png')&&!text.includes('.sag-figures'))));
 const figure=candidate.figures[0];assert(figure.path.includes('/figures/'),figure.path);
 assert((await web('load_image',{path:figure.path})).startsWith('data:image/png;base64,'));
 fs.unlinkSync(image); // Only the synthetic copy: a saved answer should keep its snapshot.
 assert((await web('load_image',{path:figure.path})).startsWith('data:image/png;base64,'));
 assert.equal(fs.readFileSync(source,'utf8'),markdown);
 browser=await chromium.launch({headless:true,...(process.env.CHROMIUM_PATH?{executablePath:process.env.CHROMIUM_PATH}:{}),args:['--no-sandbox','--no-proxy-server']});
 const context=await browser.newContext({locale:'zh-CN',viewport:{width:1280,height:900}});
 await context.addInitScript(value=>localStorage.setItem('sag.web.code',value),code);
 const page=await context.newPage(),errors=[];page.on('pageerror',error=>errors.push(error.message));
 await page.goto(origin);await page.locator('.workspace-switch .nav-item').first().click();
 await page.locator(`[title="${question}"]`).click();await page.locator('.figure-thumb img[src^="data:image/"]').first().waitFor({timeout:30000});
 await page.locator('.figure-thumb').first().click();await page.locator('.figure-viewer-stage img').waitFor();
 await page.locator('.figure-viewer-top button').click();await page.locator('.answer-text [data-citation]').first().click();
 await page.locator('.citation-figures .figure-thumb img[src^="data:image/"]').waitFor();assert.deepEqual(errors,[]);
 if(process.env.SAG_TEST_REPORT_DIR){await page.screenshot({path:path.join(process.env.SAG_TEST_REPORT_DIR,`personal-figure-${process.env.SAG_TEST_VARIANT||'personal'}.png`)});
  fs.writeFileSync(path.join(process.env.SAG_TEST_REPORT_DIR,`personal-figure-${process.env.SAG_TEST_VARIANT||'personal'}.json`),JSON.stringify({
   binary_sha256:createHash('sha256').update(fs.readFileSync(binary)).digest('hex'),source:'synthetic',model:'local fixture',
   checks:['indexed Markdown image','persisted cited answer','snapshot survives source image deletion','browser gallery and source panel']},null,2)+'\n')}
 await context.close();console.log('PASS: 个人 Web 图片问答、快照保留与浏览器引用。');
})().catch(error=>{console.error(error.stack);process.exitCode=1})
.finally(async()=>{if(browser)await browser.close();if(started)try{cli('service','stop')}catch(error){console.error(error.message);process.exitCode=1}if(model.listening)await new Promise(resolve=>model.close(resolve));fs.rmSync(stage,{recursive:true,force:true})});
