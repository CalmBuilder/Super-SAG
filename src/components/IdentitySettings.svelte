<script lang="ts">
 import {onMount, tick} from 'svelte';
 import {enterpriseRequest as api, EnterpriseError} from '../lib/enterprise-connection';
 import {language} from '../lib/i18n';
 import {icon} from '../lib/icons';

 export let onHelp:()=>void;
 const endpoint='platform/identity';
 const blank={name:'',issuer:'',authorization:'',token:'',jwks:'',client_id:'',client_secret:''};
 type Config=typeof blank;
 type Status={version:number;updated:number;enabled:boolean;source:'file'|'managed'|'none';callback:string;current:Config|null;previous:Config|null;has_previous:boolean;previous_enabled:boolean;verified:string|null;unreadable:boolean};
 type Operation='apply'|'disable'|'rollback';
 type Check='discover'|'check'|'test';
 type Field={key:keyof Config;label:string;hint:string;example:string};
 const trustFields=['issuer','authorization','token','jwks','client_id'] as const;
 const lifetime=new AbortController();
 let status:Status|undefined,config={...blank},previous=false,working=false;
 let connected=false,waiting=false,verified='',until=0,serial=0;
 let notice='',error='',copyNote='',password='',action:Operation='apply';
 let placement:'summary'|'discovery'|'test'='summary',message:HTMLDivElement|undefined;
 let timer:ReturnType<typeof setTimeout>|undefined,confirmation:HTMLDialogElement,passwordInput:HTMLInputElement;
 let callback:HTMLInputElement;
 $: en=$language==='en';
 $: current=status?.current;
 $: changed=!!current&&trustFields.some(k=>config[k]!==current?.[k]);
 $: needsSecret=!previous&&(!current||changed);
 $: ready=!!config.name.trim()&&trustFields.every(k=>!!config[k].trim())&&(!needsSecret||!!config.client_secret);
 $: fields=[
  {key:'name',label:en?'Provider name':'身份服务名称',example:en?'Company portal':'企业门户',hint:en?'Choose a name employees will recognize.':'填写员工熟悉的身份系统名称，方便识别登录入口。'},
  {key:'issuer',label:en?'Issuer':'签发者',example:'https://id.example.org',hint:en?'Copy the exact issuer. The three endpoints below must use the same HTTPS host and port. Ask the operator to trust private origins.':'原样复制 issuer。下面三个地址须与它同源，使用相同的 HTTPS 域名和端口。内网地址须由部署者明确信任。'},
  {key:'authorization',label:en?'Authorization endpoint':'授权地址',example:'https://id.example.org/authorize',hint:en?'The browser opens this address for sign-in.':'员工浏览器在这里打开统一登录页。'},
  {key:'token',label:en?'Token endpoint':'令牌地址',example:'https://id.example.org/token',hint:en?'The enterprise server exchanges a sign-in code here.':'企业服务器在这里用授权码换取登录凭证。'},
  {key:'jwks',label:en?'Public keys (JWKS)':'公钥地址（JWKS）',example:'https://id.example.org/keys',hint:en?'Use the provider’s public key set URL for signature checks.':'填写身份服务公布的公钥集地址，供服务器验证签名。'},
  {key:'client_id',label:en?'Client ID':'客户端编号',example:'super-sag',hint:en?'Copy the ID of the Super-SAG client registered at the provider.':'在身份服务中注册 Super-SAG 后，复制分配的 client_id。'},
  {key:'client_secret',label:en?'Client secret':'客户端密钥',example:'',hint:previous?
   (en?'Testing uses the secret stored with this version.':'测试将使用该版本保存的密钥。'):
   needsSecret?(en?'Enter the secret from the same provider registration. It will never be displayed again.':'填写同一客户端的密钥。首次配置或更换地址、编号后必须重填，已保存的密钥不会回显。'):
   (en?'Leave blank to keep the stored secret, or enter a new secret to replace it.':'留空沿用已保存的密钥。要更换密钥，请输入新值。')},
 ] satisfies Field[];
 $: restoreOff=previous&&!status?.previous_enabled;
 $: if(message&&(notice||error))message.scrollIntoView({block:'nearest'});
 $: confirmLabel=action==='disable'?(en?'Confirm disable':'确认停用'):action==='rollback'||previous?(en?'Confirm restore':'确认恢复'):(en?'Confirm save':'确认保存');

 function invalidate(){
  serial++;
  clearTimeout(timer);
  waiting=connected=false;
  verified=error=notice='';
 }
 function edit(usePrevious:boolean){
  invalidate();
  previous=usePrevious;
  const saved=previous?status?.previous:status?.current;
  config={...(saved??blank),client_secret:''};
 }
 function failure(e:unknown){
  if(e instanceof EnterpriseError){
   if(e.status===409||e.code==='scope_changed')return en?'Settings changed. Reload, then test again.':'配置已变化，请重新加载后再测试。';
   if(e.status===401)return en?'Check your local password and sign-in session.':'请核对本地口令，确认当前会话仍有效。';
   if(e.status===429)return en?'Too many attempts. Wait before retrying.':'操作过于频繁，请稍后重试。';
   if(e.status===403)return en?'Check administrator access and provider settings.':'请核对系统管理权限及身份服务配置。';
   if(e.status===400)return en?'Check the issuer, client details and endpoint addresses.':'请核对签发者、客户端信息和各地址。';
  }
  return en?'Could not confirm the result. Check the network and reload settings.':'无法确认操作结果，请检查网络并重新加载配置。';
 }
 const read=()=>api<Status>(endpoint,undefined,undefined,lifetime.signal);
 async function reload(){
  working=true;
  invalidate();
  placement='summary';
  try{status=await read();edit(false)}
  catch(e){error=failure(e)}
  finally{working=false}
 }
 onMount(()=>{void reload();return ()=>{invalidate();lifetime.abort();config.client_secret=password=''}});
 async function copy(){
  if(!status)return;
  try{await navigator.clipboard.writeText(status.callback);copyNote=en?'Copied':'已复制'}
  catch{callback.focus();callback.select();copyNote=en?'Address selected. Copy it manually.':'地址已选中，请手动复制。'}
 }
 function elapsed(){
  if(Date.now()<until)return false;
  invalidate();
  error=en?'Test expired. Run the sign-in test again.':'测试已过期，请重新测试登录。';
  return true;
 }
 async function poll(id:number,ticket:string){
  if(id!==serial||elapsed())return;
  try{
   const fresh=await read();
   if(id!==serial||elapsed())return;
   if(fresh.version!==status?.version){
    invalidate();
    error=en?'Another administrator changed these settings. Reload before continuing.':'其他管理员已修改配置，请重新加载。';
   }else if(fresh.verified===ticket){
    waiting=false;
    verified=ticket;
    notice=en?'Sign-in verified':'登录测试通过';
    timer=setTimeout(elapsed,Math.max(0,until-Date.now()));
   }else timer=setTimeout(()=>void poll(id,ticket),1500);
  }catch(e){if(id===serial){invalidate();error=failure(e)}}
 }
 async function check(kind:Check){
  if(!status||working)return;
  const hadConnection=connected;
  invalidate();
  placement=kind==='discover'?'discovery':'test';
  const id=serial;
  let popup:Window|null=null;
  if(kind==='test'){
   popup=window.open('about:blank','_blank');
   if(!popup){
    connected=hadConnection;
    error=en?'Allow pop-ups for this site, then try again.':'请允许本站打开新标签页后重试。';
    return;
   }
   popup.opener=null;
  }
  working=true;
  const base={action:kind,version:status.version};
  const details=previous?{previous:true}:{config};
  try{
   if(kind==='discover'){
    const values=await api<Pick<Config,'authorization'|'token'|'jwks'>>(endpoint,{...base,issuer:config.issuer},undefined,lifetime.signal);
    config={...config,authorization:values.authorization,token:values.token,jwks:values.jwks};
    notice=en?'Addresses filled. Verify them against your provider settings.':'已填写三个地址，请与身份服务的配置逐一核对。';
   }else if(kind==='check'){
    await api(endpoint,{...base,...details},undefined,lifetime.signal);
    connected=true;
    notice=en?'Connection checked. Continue with the sign-in test.':'连接检查通过，请继续测试登录。';
   }else{
    const result=await api<{redirect:string;ticket:string}>(endpoint,{...base,...details},undefined,lifetime.signal);
    if(!popup||popup.closed||!result.ticket)throw new Error();
    popup.location.replace(result.redirect);
    connected=waiting=true;
    until=Date.now()+300000;
    notice=en?'Complete sign-in in the new tab, then return here within five minutes.':'请在新标签页完成登录，5 分钟内返回此页。';
    timer=setTimeout(()=>void poll(id,result.ticket),1000);
   }
  }catch(e){popup?.close();connected=kind==='test'&&hadConnection;error=failure(e)}
  finally{working=false}
 }
 async function confirmChange(next:Operation){
  if(working||(next==='apply'&&(!verified||elapsed())))return;
  action=next;
  password=error='';
  confirmation.showModal();
  await tick();
  passwordInput.focus();
 }
 function closePrompt(){
  password=error='';
  confirmation.close();
 }
 async function save(){
  if(working||!status||!password)return;
  if(action==='apply'&&(!verified||elapsed())){confirmation.close();password='';return}
  working=true;error='';
  try{
   await api(endpoint,{action,version:status.version,password,...(action==='apply'?{ticket:verified}:{})},undefined,lifetime.signal);
   closePrompt();
   invalidate();
   config.client_secret='';
   try{
    status=await read();edit(false);placement='summary';
    notice=status.enabled?(en?'Settings saved. Single sign-on is enabled.':'已保存，统一登录已启用。'):(en?'Single sign-on is disabled.':'统一登录已停用。');
   }catch{location.reload()}
  }catch(e){error=failure(e)}
  finally{password='';working=false}
 }
</script>

{#snippet feedback()}
 {#if (notice||error)&&!confirmation?.open}
  <div class="message" bind:this={message}>
   {#if error}
    <p role="alert">{error}</p>
    <button type="button" class="outline" disabled={working} onclick={reload}>{en?'Reload settings':'重新加载'}</button>
   {:else}
    <p role="status">{notice}</p>
   {/if}
   <button type="button" class="icon-button" aria-label={en?'Dismiss message':'关闭提示'} onclick={()=>{notice=error=''}}>{@html icon('close')}</button>
  </div>
 {/if}
{/snippet}

<div class="identity">
 {#if status}
  {#if status.unreadable}<p role="alert">{en?'Managed settings cannot be read. Check the instance key. Local sign-in is still available.':'托管配置不可读，请检查实例密钥，仍可使用本地登录。'}</p>{/if}
  <section class="settings-group summary">
   <div class="setting-row">
    <div>
     <strong class:enabled={status.enabled}>{status.enabled?(en?'Enabled':'已启用'):(en?'Disabled':'未启用')}</strong>
     <p>{status.source==='file'?(en?'Operator file':'部署配置文件'):status.source==='managed'?(en?'Web settings':'网页配置'):(en?'No configuration':'尚未配置')} · {en?'Version':'版本'} {status.version}
      {#if status.updated>0} · {new Date(status.updated*1000).toLocaleString(en?'en':'zh-CN')}{/if}</p>
    </div>
    <div class="actions">
     <button type="button" class="outline" onclick={onHelp}>{@html icon('help')}{en?'Setup guide':'配置说明'}</button>
     {#if status.enabled}<button type="button" class="outline" disabled={working} onclick={()=>confirmChange('disable')}>{en?'Disable':'停用'}</button>{/if}
    </div>
   </div>
   {#if placement==='summary'}{@render feedback()}{/if}
   <div class="setting-row">
    <div class="address">
     <strong>{en?'Callback URL':'回调地址'}</strong>
     <p>{en?'Register this exact address with your identity provider.':'先把此地址原样登记到身份服务的回调地址列表中。'}</p>
     <input aria-label={en?'Callback URL':'回调地址'} bind:this={callback} readonly value={status.callback}/>
    </div>
    <div class="actions">
     <button type="button" class="outline" onclick={copy}>{@html icon('copy')}{en?'Copy callback URL':'复制回调地址'}</button>
     {#if copyNote}<small role="status">{copyNote}</small>{/if}
    </div>
   </div>
  </section>
  <header class="settings-group-heading">
   <h3>{previous?(en?'Previous configuration':'上一版配置'):(en?'Identity provider (OIDC)':'身份服务（OIDC）')}</h3>
   {#if status.has_previous}
    <button type="button" class="outline" disabled={working} onclick={()=>edit(!previous)}>{@html icon('history')}{previous?(en?'Back to current':'返回当前配置'):(en?'Restore previous':'恢复上一版')}</button>
   {/if}
  </header>
  {#if restoreOff}
   <div class="settings-group"><div class="setting-row">
    <p>{en?'The previous version had single sign-on disabled. You can still sign in with a local password.':'上一版未启用统一登录。恢复后仍可使用本地口令登录。'}</p>
    <button type="button" class="outline" disabled={working} onclick={()=>confirmChange('rollback')}>{en?'Restore disabled state':'恢复停用状态'}</button>
   </div></div>
  {:else}
   <fieldset class="settings-group" disabled={working} aria-label={en?'Provider details':'身份服务配置'}>
    {#each fields as field}
     <div class="setting-row field">
      <div>
       <label for={'oidc-'+field.key}>{field.label}</label>
       <p id={'hint-'+field.key}>{field.hint}</p>
      </div>
      <div class="control">
       <input type={field.key==='client_secret'?'password':'text'} name={field.key} id={'oidc-'+field.key}
        aria-describedby={'hint-'+field.key} autocomplete={field.key==='client_secret'?'new-password':'off'} spellcheck="false"
        placeholder={field.example} readonly={previous} value={config[field.key]}
        oninput={e=>{invalidate();config[field.key]=e.currentTarget.value}}/>
       {#if field.key==='issuer'&&!previous}
        <button type="button" class="outline" disabled={!config.issuer.trim()} onclick={()=>check('discover')}>{en?'Discover endpoints':'自动发现'}</button>
       {/if}
      </div>
      {#if field.key==='issuer'&&placement==='discovery'}{@render feedback()}{/if}
     </div>
    {/each}
   </fieldset>
   <div class="settings-group">
    <div class="setting-row tests">
     <div>
      <strong>{en?'Verify before saving':'验证后生效'}</strong>
      <p>{en?'Test with a real provider account in a new tab. Editing any field cancels the result. Local password sign-in remains available.':'在新标签页用身份服务账号实际登录。改动任一字段后须重新测试。本地口令登录始终可用。'}</p>
     </div>
     <div class="actions">
      <button type="button" class="outline" disabled={working||!ready} onclick={()=>check('check')}>{en?'Test connection':'测试连接'}</button>
      <button type="button" class="outline" disabled={working||!connected||waiting} onclick={()=>check('test')}>{@html icon('externalLink')}{en?'Test sign-in':'测试登录'}</button>
      <button type="button" class="primary" disabled={working||!verified} onclick={()=>confirmChange('apply')}>{previous?(en?'Restore and enable':'恢复并生效'):(en?'Save and enable':'保存并生效')}</button>
     </div>
    </div>
    {#if placement==='test'}{@render feedback()}{/if}
   </div>
  {/if}
 {:else if working}<p role="status">{en?'Loading settings…':'正在加载配置…'}</p>
 {:else}{@render feedback()}{/if}
 <dialog bind:this={confirmation} aria-labelledby="apply-identity" oncancel={e=>{e.preventDefault();if(!working)closePrompt()}}>
  <form onsubmit={e=>{e.preventDefault();void save()}}>
   <h3 id="apply-identity">{confirmLabel}</h3>
   <p>{action!=='disable'&&(changed||status?.unreadable)?(en?'Changing providers, endpoints or client ID removes existing account links and signs linked users out.':'更换身份服务、信任地址或客户端编号，将清除原有绑定并注销已绑定用户。'):action!=='apply'?(en?'Linked users will be signed out. Their account links are kept.':'已绑定的用户将退出登录，保留账号绑定。'):(en?'This will update sign-in for the entire instance.':'此操作会更新整个平台的登录方式。')}</p>
   <label for="local-confirm">{en?'Current local password':'当前本地口令'}</label>
   <input id="local-confirm" name="password" type="password" autocomplete="current-password" required disabled={working} bind:this={passwordInput} bind:value={password}/>
   {#if error}<p role="alert">{error}</p>{/if}
   <div class="actions">
    <button type="button" class="outline" disabled={working} onclick={closePrompt}>{en?'Cancel':'取消'}</button>
    <button type="submit" class="primary" disabled={working||!password}>{confirmLabel}</button>
   </div>
  </form>
 </dialog>
</div>

<style>
 .identity{font-size:var(--text-ui);line-height:1.5}
 .identity .settings-group-heading{flex-wrap:wrap;margin:20px 0 10px}
 fieldset.settings-group{min-width:0;padding:0}
 fieldset .setting-row{display:grid;grid-template-columns:minmax(170px,2fr) minmax(0,3fr);align-items:center}
 label{display:block;font-weight:500}
 .control,.actions{display:flex;align-items:center;gap:8px;min-width:0}
 .actions{flex-wrap:wrap;flex-shrink:0}
 .address{flex:1 1 270px}
 .address input{margin-top:8px}
 .address input,.control input:not([name=name]){font-family:var(--font-mono);font-size:12px}
 input{min-width:0;width:100%;min-height:34px;padding:7px 10px;background:var(--color-panel);border:1px solid var(--color-rule);border-radius:6px;color:var(--color-ink);box-sizing:border-box;font:inherit}
 input[readonly]{color:var(--color-secondary)}
 button{flex-shrink:0;min-height:34px}
 .summary .setting-row,.tests,.setting-row:has(>button){flex-wrap:wrap}
 .tests>div:first-child{flex:1 1 250px}
 .enabled{color:var(--color-success)}
 .message{grid-column:1/-1;display:flex;flex-wrap:wrap;align-items:center;gap:8px;min-width:0;background:var(--color-panel);padding:8px 16px}
 .identity .message p{flex:1 1 150px;font-size:var(--text-ui);margin:0}
 .identity .message p[role=status]{color:var(--color-ink)}
 .message :global(.icon){width:15px;height:15px}
 [role=alert]{color:var(--color-danger)}
 dialog{margin:auto;width:min(420px,calc(100vw - 28px))}
 form{padding:20px}
 form h3{margin:0}
 form p{margin:12px 0;color:var(--color-secondary)}
 form input{margin-top:6px}
 form .actions{justify-content:flex-end;margin-top:16px}
 :is(input,button):focus-visible{outline:2px solid var(--color-focus);outline-offset:2px}
 @media(max-width:850px){
  fieldset .setting-row{grid-template-columns:minmax(0,1fr);gap:8px}
  .control{flex-wrap:wrap}
  .control input{flex:1 1 170px}
  .identity .setting-row{gap:10px}
  .actions{flex-shrink:1;max-width:100%}
 }
</style>
