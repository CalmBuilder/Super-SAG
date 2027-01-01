<script lang="ts">
 import {onMount} from 'svelte';
 import {Button} from 'bits-ui';
 import {connectWeb,disconnectWeb,onWebAccessCodeRequired,onWebSignOut,savedWebCode} from './lib/web-connection';
 import {enterprise, enterpriseListen, enterpriseRequest, enterEnterprise, EnterpriseError,
   refreshSharedAccess,refreshEnterpriseAccess, handoverError, type EnterpriseSession} from './lib/enterprise-connection';
 import {icon,logo} from './lib/icons';
 import {t,language,setLanguage,resolveBrowserLanguage} from './lib/i18n';
 import Modal from './components/ui/Modal.svelte';
 import Handover from './components/Handover.svelte';
 import EnterpriseManagement from './components/EnterpriseManagement.svelte';
 import AccountSecurity from './components/AccountSecurity.svelte';
 import AuditLog from './components/AuditLog.svelte';
 let auditView:'tenant'|'platform'|undefined;
 let securityOpen=false;
 import App from './App.svelte';

 let connected=false,checking=true,busy=false,requiresCode=true,code='',error='';
 let login='',password='',session:EnterpriseSession|undefined,generation=0;
 let accountOpen=false,oidc=false,providerName='',providerRead=0;
 type Management='users'|'members'|'organizations'|'access';
 let management:''|Management='';
 let request_id='',pendingRequest='',pendingUntil=0;
 const pendingKey='sag.delegation.request';
 const validRequest=/^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$/;
 function openManagement(start:Management){
  closeAccount();
  management=start;
  history.pushState({sagManagement:true},'');
 }
 function closeManagement(){
  if(!management)return;
  management='';request_id='';
  if(history.state?.sagManagement)history.back();
 }
 function reviewPending(){
  if(!pendingRequest||!session?.tenant_id||!session.member_id)return;
  const id=pendingRequest;
  pendingRequest='';
  if(Date.now()>=pendingUntil)return;
  request_id=id;
  openManagement('access');
 }
 function readApprovalLink(){
  const prefix='#delegation=';
  if(!location.hash.startsWith(prefix))return;
  const id=location.hash.slice(prefix.length);
  history.replaceState(history.state,'',location.pathname+location.search);
  pendingRequest=validRequest.test(id)?id:'';
  pendingUntil=Date.now()+300000;
  reviewPending();
 }
 function resumeReview(){
  // Carry only the opaque request ID across the identity provider in this tab.
  // The server authenticates the employee and department again on preview and approval.
  try{
   const saved=sessionStorage.getItem(pendingKey);
   sessionStorage.removeItem(pendingKey);
   if(saved&&!location.hash){
    const [id,until]=saved.split('/');
    if(validRequest.test(id)&&Number(until)>Date.now()){
     pendingRequest=id;pendingUntil=Number(until);
    }
   }
  }catch{/* The employee can still enter the request ID by hand. */}
  readApprovalLink();
 }
 function signInWithProvider(){
  if(pendingRequest){
   try{sessionStorage.setItem(pendingKey,pendingRequest+'/'+pendingUntil)}
   catch{/* Storage may be disabled. */}
  }
  location.assign('/enterprise/auth/oidc/login');
 }
 async function refreshProvider(signal?:AbortSignal){
  const revision=++providerRead;
  try{
   const info=await enterpriseRequest<{enabled:boolean;name?:string}>('auth/status',undefined,undefined,signal);
   if(disposed||revision!==providerRead)return;
   oidc=info.enabled;providerName=info.enabled?info.name??'':'';
  }catch{
   if(!disposed&&revision===providerRead){oidc=false;providerName=''}
  }
 }
 let confirmMember:string|undefined,exitVersion:number|undefined;
 let refreshing=false,disposed=false;
 const roles={owner:'所有者',admin:'管理员',member:'成员'};
 $:selected=session?.memberships.find(member=>member.member_id===session?.member_id);
 $:active=session?.memberships.filter(member=>member.state==='active')??[];
 $:invited=session?.memberships.filter(member=>member.state==='invited')??[];
 $:canManage=selected?.role==='owner'||selected?.role==='admin';

 async function signIn(accessCode:string){
  busy=true;error='';
  try{const session=await connectWeb(accessCode.trim());if(session){requiresCode=session.accessCodeRequired;connected=true;code='';}}
  catch(e){error=e instanceof Error?e.message:String(e);}
  finally{busy=false;}
 }
 function signOut(){disconnectWeb();connected=false;}
 function useSession(next?:EnterpriseSession){
  auditView=undefined;
  securityOpen=false;
  session=next;
  enterEnterprise(next);
  generation++;
  closeManagement();
  if(next)reviewPending();
  else {pendingRequest='';void refreshProvider()}
 }
 async function enterpriseAction(action:()=>Promise<void>){
  if(busy)return;
  busy=true;error='';
  try{await action()}
  catch(e){
   if(e instanceof EnterpriseError&&e.status===401)useSession();
   error=e instanceof Error?e.message:String(e);
  }finally{busy=false;}
 }
 function loginEnterprise(){
  return enterpriseAction(async()=>{
   useSession(await enterpriseRequest<EnterpriseSession>('login',{login:login.trim(),password}));
   password='';
  });
 }
 function switchTenant(tenant_id:string){
  if(!session||!tenant_id||tenant_id===session.tenant_id)return;
  return enterpriseAction(async()=>{
   const next=await enterpriseRequest<EnterpriseSession>('switch',{tenant_id,scope_version:session!.scope_version});
   closeAccount();useSession(next);
  });
 }
 function accept(member_id:string){
  return enterpriseAction(async()=>{
   const next=await enterpriseRequest<EnterpriseSession>('accept',{member_id});
   session=next;
  });
 }
 function signOutEnterprise(){
  return enterpriseAction(async()=>{
   await enterpriseRequest('logout',{});
   closeAccount();useSession();
  });
 }
 function closeAccount(){accountOpen=false;confirmMember=undefined;exitVersion=undefined;error='';}
 function openAccount(){error='';accountOpen=true;}
 function leave(){
  if(!confirmMember||!exitVersion)return;
  const body={member_id:confirmMember,action:'remove',acl_version:exitVersion};
  confirmMember=undefined;
  return enterpriseAction(async()=>{
   try{
    const next=await enterpriseRequest<EnterpriseSession>('member',body,session);
    closeAccount();useSession(next);
   }catch(reason){
    if(reason instanceof EnterpriseError&&reason.status===401)throw reason;
    error=handoverError(reason);
   }
  });
 }

 async function synchronize(){
  if(disposed||busy||refreshing||!session)return;
  refreshing=true;
  const previous=session,version=generation;
  try{
   const next=await enterpriseRequest<EnterpriseSession>('session');
   if(disposed||busy||generation!==version)return;
   if(next.login!==previous.login){
    closeAccount();useSession();error='会话已更新，请重新登录。';return;
   }
   if(next.scope_version!==previous.scope_version||next.tenant_id!==previous.tenant_id&&previous.tenant_id){
    closeAccount();
    useSession({...next,tenant_id:null,member_id:null,acl_version:null});
    error='租户范围已更新，请重新选择。';
   }else if(previous.tenant_id&&next.acl_version===null){
    closeAccount();useSession({...next,tenant_id:null,member_id:null});
   }else if(previous.tenant_id&&next.acl_version!==previous.acl_version){
    const lost=await refreshEnterpriseAccess(next);
    if(disposed||busy||generation!==version)return;
    if(lost){closeAccount();useSession(next)}
    else session=next;
   }else{
    session=previous.tenant_id?next:{...next,tenant_id:null,member_id:null,acl_version:null};
   }
   if(previous.tenant_id&&generation===version)await refreshSharedAccess();
  }catch(e){
   if(e instanceof EnterpriseError&&e.status===401&&generation===version){
    closeAccount();useSession();error='会话已过期，请重新登录。';
   }
  }finally{refreshing=false;}
 }

 onMount(()=>{
  setLanguage(resolveBrowserLanguage(navigator.language));
  if(enterprise){
   const abort=new AbortController();
   resumeReview();
   window.addEventListener('popstate',()=>{management='';request_id='';},{signal:abort.signal});
   window.addEventListener('hashchange',readApprovalLink,{signal:abort.signal});
   void refreshProvider(abort.signal);
   void enterpriseRequest<EnterpriseSession>('session',undefined,undefined,abort.signal)
    .then(next=>{if(!disposed)useSession(next)})
    .catch(e=>{if(!disposed&&!(e instanceof EnterpriseError&&e.status===401))error='无法连接网页服务'})
    .finally(()=>{if(!disposed)checking=false});
   const stop=enterpriseListen('enterprise-session-changed',()=>void synchronize());
   const timer=setInterval(()=>void synchronize(),2500);
   return ()=>{disposed=true;abort.abort();clearInterval(timer);stop();enterEnterprise()};
  }
  void signIn(savedWebCode()).finally(()=>{checking=false;});
  const stopSignOut=onWebSignOut(()=>{connected=false;error='请重新输入网页访问码。';});
  const stopAccessCode=onWebAccessCodeRequired(required=>requiresCode=required);
  return ()=>{stopSignOut();stopAccessCode();};
 });
</script>

<svelte:window onfocus={()=>{if(enterprise){if(session)void synchronize();else void refreshProvider()}}}/>

{#snippet tenantChoices()}
 <label class="tenant-field" for="enterprise-tenant">{$t('知识库')}</label>
 <select id="enterprise-tenant" value={session?.tenant_id??''} onchange={event=>switchTenant(event.currentTarget.value)} disabled={busy||!active.length}>
  {#if !session?.tenant_id}<option value="" disabled>{$t('请选择知识库')}</option>{/if}
  {#each active as member (member.tenant_id)}<option value={member.tenant_id}>{member.name}</option>{/each}
 </select>
 {#each invited as invitation (invitation.member_id)}
  <div class="access-row"><span>{invitation.name}</span><Button.Root type="button" class="outline" onclick={()=>accept(invitation.member_id)} disabled={busy}>{$t('确认加入')}</Button.Root></div>
 {/each}
 {#if !active.length&&!invited.length}<p>{$t('当前账号还没有可访问的知识库。')}</p>{/if}
{/snippet}

{#if !enterprise&&connected}
 <App onWebSignOut={requiresCode?signOut:undefined}/>
{:else if enterprise&&session?.tenant_id}
 {#key generation}
  <App onWebSignOut={()=>void signOutEnterprise()} managementOpen={!!management}
   onManageEnterprise={()=>openManagement('organizations')}>
   {#snippet workspaceControls(canLeave:()=>Promise<boolean>)}
    <Button.Root type="button" class="outline tenant-switch" aria-label={$t('切换租户')} title={selected?.name} onclick={async()=>{if(await canLeave())openAccount()}}>
     {@html icon('globe')}<span>{selected?.name}</span>{@html icon('down')}
    </Button.Root>
   {/snippet}
  </App>
 {/key}
{:else if checking}
 <main class="web-login" role="status">{$t('正在连接…')}</main>
{:else if enterprise&&session&&!management}
 <main class="web-login">
  <section class="login-card">
   <div class="web-brand">{@html logo}<h1>Super-SAG</h1></div>
   {#if pendingRequest}<p>{$language==='en'?'Choose the department for this request to review it.':'请选择申请对应的部门，核对后再授权。'}</p>{/if}
   {@render tenantChoices()}
   {#if session.is_system_admin}<Button.Root type="button" class="outline" onclick={()=>auditView='platform'} disabled={busy}>{$t('平台审计')}</Button.Root>{/if}
   {#if session.is_system_admin}<Button.Root type="button" class="outline" onclick={()=>openManagement('users')} disabled={busy}>{$t('系统管理')}</Button.Root>{/if}
   {#if error}<p class="form-error" role="alert">{$t(error)}</p>{/if}
   <Button.Root type="button" class="outline" onclick={()=>securityOpen=true} disabled={busy}>{$t('账号安全')}</Button.Root>
   <Button.Root type="button" class="outline" onclick={signOutEnterprise} disabled={busy}>{$t('退出登录')}</Button.Root>
  </section>
 </main>
{:else if !management}
 <main class="web-login">
  <form class="login-card" onsubmit={event=>{event.preventDefault();void (enterprise?loginEnterprise():signIn(code))}}>
   <div class="web-brand">{@html logo}<h1>Super-SAG</h1></div>
   {#if enterprise}
    {#if pendingRequest}<p>{$language==='en'?'Sign in to review the application request.':'请先登录，再核对应用的委托申请。'}</p>{/if}
    <label for="enterprise-user">{$t('账号')}</label>
    <input id="enterprise-user" bind:value={login} autocomplete="username" spellcheck="false" required/>
    <label for="enterprise-password">{$t('口令')}</label>
    <input id="enterprise-password" type="password" bind:value={password} autocomplete="current-password" required/>
   {:else}
    <label for="web-code">{$t('网页访问码')}</label>
    <input id="web-code" type="password" bind:value={code} autocomplete="current-password" spellcheck="false" required/>
   {/if}
   {#if error}<p class="form-error" role="alert">{$t(error)}</p>{/if}
   <button class="primary" disabled={busy||(enterprise?!login.trim()||!password:!code.trim())}>{$t(busy?'正在连接…':enterprise?'登录':'进入知识库')}</button>
   {#if enterprise&&oidc}
    <button type="button" title={providerName||undefined} disabled={busy} onclick={signInWithProvider}>{$language==='en'?'Enterprise sign-in':'企业统一登录'}</button>
   {/if}
  </form>
 </main>
{/if}

{#if enterprise&&session&&management}
 {#key [generation,session.member_id,selected?.role,session.is_system_admin,request_id].join('/')}
  <EnterpriseManagement {session} {request_id} initial={management} onBack={closeManagement}/>
 {/key}
{/if}

{#if securityOpen&&enterprise&&session}
 <AccountSecurity onClose={()=>securityOpen=false} onSuccess={()=>{closeAccount();useSession();error='口令已修改，请重新登录。'}}/>
{/if}
{#if accountOpen&&session?.tenant_id}
 <Modal label={$t('切换租户')} onClose={closeAccount}>
  <div class="dialog-head"><h2>{$t('切换租户')}</h2></div>
  <div class="dialog-body tenant-dialog">
   <p>{session.login}{selected?' · '+$t(roles[selected.role]):''}</p>
   {@render tenantChoices()}
   {#if error}<p class="form-error" role="alert">{$t(error)}</p>{/if}
   {#if session.is_system_admin}<Button.Root type="button" class="outline" onclick={()=>auditView='platform'} disabled={busy}>{$t('平台审计')}</Button.Root>{/if}
   {#if canManage}<Button.Root type="button" class="outline" onclick={()=>auditView='tenant'} disabled={busy}>{$t('租户审计')}</Button.Root>{/if}
   {#if canManage}
    <Button.Root type="button" class="outline" onclick={()=>openManagement('members')} disabled={busy}>{$t('成员管理')}</Button.Root>
   {/if}
   {#if confirmMember}
    <Handover target={{member_id:confirmMember}} onMember={row=>exitVersion=row.acl_version}/>
    <div class="access-row" role="group" aria-label={$t('确认成员操作')}>
     <span>{$t('将撤销本部门的直接授权和 Key，停止任务。')}</span>
     <Button.Root type="button" onclick={()=>confirmMember=undefined}>{$t('取消')}</Button.Root>
     <Button.Root type="button" class="primary" onclick={leave} disabled={busy||!exitVersion}>{$t('确认')}</Button.Root>
    </div>
   {/if}
  </div>
  <div class="dialog-footer">
   {#if selected&&selected.role!=='owner'&&!confirmMember}
    <Button.Root type="button" class="outline" onclick={()=>{error='';exitVersion=undefined;confirmMember=selected!.member_id}} disabled={busy}>{$t('退出知识库')}</Button.Root>
   {/if}
   <Button.Root type="button" class="outline" onclick={()=>securityOpen=true} disabled={busy}>{$t('账号安全')}</Button.Root>
   <Button.Root type="button" class="outline" onclick={signOutEnterprise} disabled={busy}>{$t('退出登录')}</Button.Root>
   <Button.Root type="button" class="primary" onclick={closeAccount}>{$t('完成')}</Button.Root>
  </div>
 </Modal>
{/if}

{#if auditView&&session&&enterprise}
 <AuditLog {session} platform={auditView==='platform'} onClose={()=>auditView=undefined}/>
{/if}

<style>
 .web-login{display:grid;place-items:center;height:100dvh;overflow:auto;padding:16px;background:var(--color-panel)}
 .login-card{box-sizing:border-box;width:min(100%,380px);display:grid;gap:12px;padding:clamp(16px,6vw,32px);border:1px solid var(--color-rule);border-radius:16px;background:var(--color-paper)}
 .web-brand{display:flex;align-items:center;gap:12px;margin-bottom:14px}.web-brand :global(img){width:32px;height:32px}.web-brand h1{margin:0;font-size:23px}
 label{font-size:13px}input,select{min-width:0;width:100%;padding:9px 12px}.primary{margin-top:4px;min-height:36px}
 .tenant-dialog{display:grid;gap:12px}.tenant-dialog p{margin:0}.tenant-field{font-weight:600}
 .access-row{display:flex;flex-wrap:wrap;align-items:center;gap:8px;padding-block:8px}

</style>
