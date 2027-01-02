// Run against an isolated fixture only. Pass secrets as JSON on stdin.
const {chromium}=require('playwright-core');
const fs=require('node:fs');
const path=require('node:path');
const assert=require('node:assert/strict');
const {origin,password,issuer,client_id,client_secret,name='企业门户',login='owner',screens,action='review'}=JSON.parse(fs.readFileSync(0,'utf8'));
assert(['cycle','apply','review'].includes(action));
assert(['localhost','127.0.0.1','[::1]'].includes(new URL(origin).hostname));
const button=(root,name)=>root.getByRole('button',{name,exact:true});
const field=(page,key)=>page.locator('.identity input[name='+key+']');
const desktop={width:1280,height:1200};
let stage='launch';
const errors=[];

async function capture(page,file){
 if(!screens)return;
 assert.equal(await page.locator('.identity input[type=password]').evaluateAll(all=>all.some(el=>el.value!=='')),false);
 await page.screenshot({path:path.join(screens,file+'.png'),animations:'disabled'});
}
async function enter(browser,en){
 stage='local sign-in';
 const page=await browser.newPage({locale:en?'en-US':'zh-CN',viewport:desktop});
 page.on('pageerror',e=>errors.push(e.name));
 page.setDefaultTimeout(16000);
 await page.goto(origin);
 await page.fill('#enterprise-user',login);
 await page.fill('#enterprise-password',password);
 await page.locator('.login-card button.primary').click();
 await button(page,en?'System administration':'系统管理').click();
 const tab=button(page.locator('.management nav'),en?'Single sign-on':'统一身份认证');
 await tab.focus();
 await page.keyboard.press('Enter');
 await field(page,'name').waitFor();
 await page.locator('.management-head h1').click();
 await page.locator('.management .settings-content').evaluate(el=>el.scrollTop=0);
 assert.equal(await field(page,'client_secret').inputValue(),'');
 return page;
}
async function help(page,en){
 stage='offline help';
 const entry=button(page,en?'Help center':'帮助中心');
 await page.context().setOffline(true);
 try{
  await entry.focus();
  await page.keyboard.press('Enter');
  const guide=page.locator('dialog.enterprise-help');
  const search=guide.locator('input[type=search]');
  await search.waitFor();
  assert(await search.evaluate(el=>el===document.activeElement));
  assert.equal(await guide.locator('nav button').count(),9);
  assert.equal(await guide.locator('article h3').textContent(),en?'Single sign-on':'统一身份认证');
  await capture(page,en?'enterprise-help-en':'enterprise-help');
  await search.fill('PKCE');
  await page.keyboard.press('Enter');
  await guide.locator('article h3:focus').waitFor();
  assert.match(await guide.locator('article').textContent(),/PKCE/);
  await search.fill('zzz-no-such-page');
  await guide.locator('[role=status]').waitFor();
  await button(guide,en?'Clear search':'清空搜索').click();
  await page.setViewportSize({width:320,height:640});
  const selector=guide.locator('select');
  for(const topic of ['start','identity','apps','folders','sharing','delegation','api','concurrency','faq']){
   await selector.selectOption(topic);
   await guide.locator('article h3').waitFor();
   assert(await guide.locator('article').evaluate(el=>el.scrollWidth<=el.clientWidth+1));
  }
  await button(guide,en?'中文':'English').click();
  await guide.getByText(en?'常见问题':'Troubleshooting',{exact:true}).filter({visible:true}).first().waitFor();
  await page.keyboard.press('Escape');
  await guide.waitFor({state:'hidden'});
  assert(await entry.evaluate(el=>el===document.activeElement));
  for(const width of [320,390,680,681,900]){
   await page.setViewportSize({width,height:760});
   const head=page.locator('.management-head');
   assert.equal(await head.locator('h1').innerText(),en?'Enterprise management':'企业管理');
   assert(await head.evaluate(el=>el.scrollWidth<=el.clientWidth+1));
   assert(await entry.evaluate(el=>el.getBoundingClientRect().right<=window.innerWidth));
   assert(await page.locator('.management .settings-content').evaluate(el=>el.scrollWidth<=el.clientWidth+1));
  }
  await page.setViewportSize(desktop);
 }finally{await page.context().setOffline(false)}
}
async function verify(page,restoring=false){
 stage='test connection';
 const save=button(page,restoring?'恢复并生效':'保存并生效');
 assert(await save.isDisabled());
 await button(page,'测试连接').click();
 await page.getByText('连接检查通过',{exact:false}).waitFor();
 stage='test sign-in';
 const [popup]=await Promise.all([page.context().waitForEvent('page'),button(page,'测试登录').click()]);
 await page.getByText('登录测试通过',{exact:true}).waitFor({timeout:25000});
 await popup.close();
 assert(await save.isEnabled());
}
async function commit(page,op,confirmation,success){
 stage='publish '+op;
 await button(page,op).click();
 const prompt=page.locator('.identity dialog[open]');
 await prompt.locator('input[name=password]').fill(password);
 await button(prompt,confirmation).click();
 await page.getByText(success,{exact:true}).waitFor();
 const dismiss=button(page,'关闭提示');
 await dismiss.focus();
 await page.keyboard.press('Enter');
 await dismiss.waitFor({state:'hidden'});
 assert.equal(await field(page,'client_secret').inputValue(),'');
 const status=await (await page.request.get(origin+'/enterprise/platform/identity')).json();
 assert(!status.current?.client_secret&&!status.previous?.client_secret);
 assert.equal(status.enabled,op!=='停用');
}
async function exercise(browser){
 const page=await enter(browser,false);
 await capture(page,'enterprise-identity-empty');
 await help(page,false);
 const english=await enter(browser,true);
 await capture(english,'enterprise-identity-empty-en');
 await help(english,true);
 await english.close();
 console.log('PASS help center offline, all nine topics, bilingual search, focus, 320/390/680/681/900px');
 stage='copy callback';
 await page.context().grantPermissions(['clipboard-read','clipboard-write'],{origin});
 await button(page,'复制回调地址').click();
 await page.getByText('已复制',{exact:true}).waitFor();
 assert.equal(await page.evaluate(()=>navigator.clipboard.readText()),origin+'/enterprise/auth/oidc/callback');
 stage='discovery';
 await field(page,'name').fill(name);
 await field(page,'issuer').fill(issuer);
 await button(page,'自动发现').click();
 await page.getByText('已填写三个地址',{exact:false}).waitFor();
 for(const key of ['authorization','token','jwks'])assert.equal(new URL(await field(page,key).inputValue()).origin,new URL(issuer).origin);
 await field(page,'client_id').fill(client_id);
 await field(page,'client_secret').fill(client_secret);
 await verify(page);
 await field(page,'name').fill(name+'2');
 assert(await button(page,'保存并生效').isDisabled());
 assert(await button(page,'测试登录').isDisabled());
 console.log('PASS discovery, connection check, provider sign-in in a new tab, edit invalidates test');
 if(action==='review')return;
 await field(page,'name').fill(name);
 await verify(page);
 const saved='已保存，统一登录已启用。';
 await commit(page,'保存并生效','确认保存',saved);
 await page.locator('.management .settings-content').evaluate(el=>el.scrollTop=0);
 await capture(page,'enterprise-identity');
 const after=await enter(browser,true);
 await capture(after,'enterprise-identity-en');
 assert(await button(after,'Test connection').isEnabled());
 await field(after,'client_id').fill('new-client');
 assert(await button(after,'Test connection').isDisabled());
 await button(after,'Setup guide').click();
 await after.locator('.enterprise-help article').waitFor();
 await after.keyboard.press('Escape');
 assert.equal(await field(after,'client_id').inputValue(),'new-client');
 console.log('PASS copied callback, mandatory new secret on client change, preserved form on help, keyboard dismiss');
 await after.close();
 if(action==='cycle'){
  await commit(page,'停用','确认停用','统一登录已停用。');
  await button(page,'恢复上一版').click();
  await verify(page,true);
  await commit(page,'恢复并生效','确认恢复',saved);
  console.log('PASS publish, disable, retest and restore, stored secret remains hidden');
 }
}
(async()=>{
 const browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH,headless:true});
 try{await exercise(browser);assert.deepEqual(errors,[]);console.log('PASS Chromium',browser.version())}
 finally{await browser.close()}
})().catch(e=>{
 console.error('FAIL',stage,e.name,e.stack.split('\n').filter(s=>s.includes('enterprise-identity-ui.cjs:')).join('\n'));
 process.exitCode=1;
});
