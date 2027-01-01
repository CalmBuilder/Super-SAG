<script lang="ts">
 import {onMount,tick} from 'svelte';
 import {enterpriseRequest as api, type EnterpriseSession} from '../lib/enterprise-connection';
 import {language,t} from '../lib/i18n';
 import ApplicationMappings, {type Mapping} from './ApplicationMappings.svelte';
 export let session:EnterpriseSession;
 export let platform=false;
 export let request_id='';
 type App={rate_limit_per_minute:number;token_minutes:number;id:string;app:string;name:string;purpose:string;callback:string;active:number;enabled:string|null;version:number;mapping_required:boolean};
 type Choice={choice:string;name:string;app:string;purpose:string;recipient:string;folder:string;share:string;organization:string;models:string};
 type Rights={evidence:boolean;save:boolean;target:string;name:string};
 type Preview={token_minutes:number;name:string;purpose:string;request_id:string;snapshot:string;callback:string;audience:string;scopes:(Rights & {scope_id:string;source:string;organization:string})[]};
 type Panel={apps:App[];mappings:Mapping[];choices:Choice[];permits:(Rights & {id:string;folder:string;app:string;recipient:string;restricted?:boolean})[];grants:(Rights & {id:string;scope_id:string;organization:string;source:string;title:string;audience:string;expires:number})[]};
 let apps:App[]=[], data:Panel|undefined, preview:Preview|undefined;
 let auth={enabled:false,bound:false}, password='',requestText=request_id,secret='',error='',busy=false;
 let review:HTMLElement;
 let name='',purpose='',callback='',choice='',evidence=false,save=false,target='',forward=false,url='',model='',proxy='direct';
 $: en=$language==='en';
 $: selected=data?.choices.find(c=>c.choice===choice);
 const run=async(fn:()=>Promise<void>)=>{
  if(busy)return;
  busy=true;error='';secret='';saved='';
  try{await fn()}catch(e){error=e instanceof Error?$t(e.message):$t('操作失败')}finally{busy=false;password=''}
 };
 async function refresh(){
  if(platform)apps=await api('platform/apps');
  else {
   auth=await api('auth/status');
   data=await api('access',undefined,session);
  }
  preview=undefined;choice='';reset();
 }
 function reset(){evidence=save=forward=false;target=url=model='';proxy='direct'}
 async function inspect(){
  preview=undefined;
  preview=await api<Preview>('access',{action:'preview',request_id:requestText.trim()},session);
  await tick();
  review?.focus();
 }
 onMount(()=>{void run(async()=>{
  await refresh();
  if(request_id&&!platform)await inspect();
 })});
 let saved='';
 function policy(a:App,form:HTMLFormElement){
  const values=new FormData(form);
  const minutes=Number(values.get('minutes'));
  if(minutes!==a.token_minutes&&!confirm(en?'Changing the lifetime cancels pending requests and unused codes. Issued tokens keep their original expiry. Continue?':'修改有效期会取消待确认的申请和未兑换的授权码。已签发令牌保留原到期时间。继续保存？'))return;
  void run(async()=>{
   await api('platform/apps',{action:'policy',app:a.id,version:a.version,rate_limit_per_minute:Number(values.get('rate')),token_minutes:minutes});
   await refresh();
   saved=a.id;
  })
 }
 function update(body:object,warning=false){
  if(warning&&!confirm(en?'Revoke access immediately? Existing grants will stop working.':'立即撤销访问权限？现有委托将失效。'))return;
  void run(async()=>{
   if(platform){
    const result=await api<{secret:string}>('platform/apps',body);
    secret=result.secret;name=purpose=callback='';
   }else await api('access',body,session);
   await refresh();
  });
 }
 function approve(p:Preview,scope_id:string){
  void run(async()=>{
   const result=await api<{redirect:string}>('access',{action:'approve',request_id:p.request_id,snapshot:p.snapshot,scope_id},session);
   preview=undefined;location.assign(result.redirect);
  })
 }
 function bind(){
  if(auth.bound&&!confirm(en?'Unlink single sign-on and sign out?':'解除统一登录绑定并退出？'))return;
  void run(async()=>{
   const result=await api<{redirect:string}>('auth/oidc/'+(auth.bound?'unbind':'bind'),{password});
   location.assign(result.redirect);
  })
 }
 function rights(r:Rights,eng:boolean){
  return [eng?'Search':'检索',r.evidence&&(eng?'Excerpts':'片段'),r.save&&(eng?'Save derived values':'保存派生值'),r.target&&(eng?'Forward to ':'转交至 ')+r.target].filter(Boolean).join(' · ')
 }
</script>

<fieldset class="access" disabled={busy}>
 {#if error}<p class="form-error" role="alert">{error}</p>{/if}
 {#if platform}
  <section>
   <h3>{en?'Register an application':'注册应用'}</h3>
   <form onsubmit={e=>{e.preventDefault();update({action:'create',name,purpose,callback})}}>
    <label>{en?'Name':'应用名称'}<input required bind:value={name}/></label>
    <label>{en?'Purpose':'用途'}<input required bind:value={purpose}/></label>
    <label>{en?'Exact callback URL':'固定回调地址'}<input required type="url" placeholder="https://example.org/callback" bind:value={callback}/></label>
    <button class="primary">{en?'Register':'注册'}</button>
   </form>
   {#if secret}<div role="status">{en?'Copy once to the application backend.':'密钥仅显示一次，请交给应用后端保管。'}<code>{secret}</code>
    <button onclick={()=>secret=''}>{en?'Hide':'隐藏'}</button></div>{/if}
   {#each apps as a (a.id+":"+a.version)}
    <article><strong>{a.name}</strong><p>{a.purpose} · {a.callback}</p>
     <p>{en?'Application ID':'应用 ID'} <span class="application-id">{a.id}</span></p>
     <div class="policy">
      <form oninput={()=>saved=''} onsubmit={e=>{e.preventDefault();policy(a,e.currentTarget)}}>
       <label>{en?'Requests per minute':'每分钟请求上限'}<input required name="rate" type="number" min="0" max="4294967295" step="1" value={a.rate_limit_per_minute}/></label>
       <label>{en?'Grant lifetime (minutes)':'委托有效期（分钟）'}<input required name="minutes" type="number" min="1" max="720" step="1" value={a.token_minutes}/></label>
       <button class="primary">{en?'Save policy':'保存策略'}</button>
      </form>
      <p>{en?'0 allows unlimited requests. REST and MCP share the same count. New grants can last 1–720 minutes and end when the employee session ends.':'请求上限填 0 表示不限，REST 和 MCP 共同计数。新委托有效期可填 1–720 分钟，员工会话结束时提前失效。'}</p>
      {#if saved===a.id}<p role="status">{en?'Policy saved':'策略已保存'}</p>{/if}
     </div>
     <button onclick={()=>update({action:'rotate',app:a.id,version:a.version},true)}>{a.active?(en?'Rotate secret':'轮换密钥'):(en?'Re-enable with new secret':'重新启用并换密钥')}</button>
     {#if a.active}<button onclick={()=>update({action:'stop',app:a.id,version:a.version},true)}>{en?'Stop':'停用'}</button>{/if}
    </article>
   {/each}
  </section>
 {:else if data}
  {#if auth.enabled||auth.bound}
   <section>
    <h3>{en?'Enterprise sign-in':'企业统一登录'}</h3>
    <p>{auth.bound?(en?'Linked to this account.':'当前账号已绑定。'):(en?'Verify your local password, then sign in with your company.':'先验证本地口令，再登录企业账号完成绑定。')}</p>
    <form onsubmit={e=>{e.preventDefault();bind()}}>
     <input type="password" aria-label={$t('口令')} placeholder={$t('口令')} autocomplete="current-password" required bind:value={password}/>
     <button>{auth.bound?(en?'Unlink':'解除绑定'):(en?'Link account':'绑定账号')}</button>
    </form>
   </section>
  {/if}
  <section>
   <h3>{en?'Review a request':'确认委托申请'}</h3>
   <p>{en?'Open the link from your application or enter its request ID. Review the source and permitted uses before approving one directory.':'打开业务应用提供的链接，或输入申请编号。请核对来源和用途，每次只授权一个目录。'}</p>
   <form onsubmit={e=>{e.preventDefault();void run(inspect)}}>
    <input aria-label={en?'Request ID':'申请编号'} placeholder={en?'Request ID':'申请编号'} required bind:value={requestText} oninput={()=>preview=undefined}/>
    <button>{en?'Review':'查看申请'}</button>
   </form>
   {#if preview}
    {@const p=preview}
    <article bind:this={review} tabindex="-1"><strong>{p.name} · {p.audience.toUpperCase()}</strong><p>{p.purpose} · {p.callback}</p>
     <p>{en?'Grant lifetime':'委托有效期'} · {p.token_minutes} {en?'min':'分钟'}</p>
     {#each p.scopes as s}
      <p>{s.source} / {s.name} · {s.organization} · {s.scope_id.slice(0,8)} · {rights(s,en)}</p>
      <button class="primary" onclick={()=>approve(p,s.scope_id)}>{en?'Approve and return':'同意并返回应用'}</button>
     {/each}
     <button onclick={()=>update({action:'deny',request_id:p.request_id})}>{en?'Decline':'拒绝'}</button>
    </article>
   {/if}
   {#each data.grants as g}
    <article>{g.name} · {g.audience.toUpperCase()} · {new Date(g.expires*1000).toLocaleString()}
     <p>{g.source} / {g.title} · {g.organization} · {g.scope_id.slice(0,8)} · {rights(g,en)}</p>
     <button onclick={()=>update({action:'revoke',grant_id:g.id},true)}>{en?'Revoke':'撤销委托'}</button>
    </article>
   {/each}
  </section>
  {#if data.apps.length}
   <section><h3>{en?'Department applications':'部门应用'}</h3>
    {#each data.apps as a}
     <article><div><strong>{a.name}</strong> · {a.purpose}</div>
      <button onclick={()=>a.enabled?update({action:'disable',enabled:a.enabled},true):update({action:'enable',app:a.app,version:a.version})}>{a.enabled?(en?'Disable':'关闭'):(en?'Enable':'启用')}</button>
     </article>
    {/each}
   </section>
   {#if data.apps.some(a=>a.enabled)}
    <ApplicationMappings {session} apps={data.apps} mappings={data.mappings} {refresh}/>
   {/if}
  {/if}
  {#if data.choices.length||data.permits.length}
   <section><h3>{en?'Directory permissions':'目录应用许可'}</h3>
    <p>{en?'Only files directly in the chosen directory. Notes and subdirectories stay private.':'只开放所选目录的直属文件，不含笔记和子目录。'}</p>
    <select aria-label={en?'Directory':'目录'} bind:value={choice} onchange={reset}>
     <option value="">{en?'Choose directory, department and application':'选择目录、接收部门和应用'}</option>
     {#each data.choices as c}<option value={c.choice}>{c.name} ({c.folder.slice(0,8)}) · {c.organization} {c.recipient} · {c.app}</option>{/each}
    </select>
    {#if selected}
     <p>{selected.app} · {selected.purpose} · {selected.recipient}</p>
     <label><input type="checkbox" bind:checked={evidence}/>{en?'Allow excerpts':'允许读取片段'}</label>
     {#if evidence}
      <label><input type="checkbox" bind:checked={save}/>{en?'Save derived values':'允许保存派生值'}</label>
      {#if selected.share}
       <select aria-label={en?'Model':'模型'} bind:value={target}>
        <option value="">{en?'No forwarding':'禁止转交模型'}</option>
        {#each JSON.parse(selected.models) as dest}<option value={JSON.stringify(dest)}>{dest.model} · {dest.url} · {dest.proxy}</option>{/each}
       </select>
      {:else}
       <label><input type="checkbox" bind:checked={forward}/>{en?'Allow one model':'允许指定模型'}</label>
       {#if forward}
        <label>URL<input type="url" bind:value={url}/></label>
        <label>{en?'Model':'模型'}<input bind:value={model}/></label>
        <label>{en?'Proxy':'代理'}<input bind:value={proxy}/></label>
       {/if}
      {/if}
     {/if}
     <button onclick={()=>update({action:'permit',choice,evidence,save:evidence&&save,target:!evidence?null:target?JSON.parse(target):forward?{url,model,proxy}:null})}>{en?'Allow application':'允许授权应用使用'}</button>
    {/if}
    {#each data.permits as p}
     <article>{p.recipient} · {p.app} · {p.id.slice(0,8)}
      {#if p.restricted}<p>{en?'Restricted directory':'受限目录'}</p>
      {:else}<p>{p.name} ({p.folder.slice(0,8)}) · {rights(p,en)}</p>{/if}
      <button onclick={()=>update({action:'remove',permit:p.id},true)}>{en?'Withdraw':'撤回许可'}</button>
     </article>
    {/each}
   </section>
  {/if}
 {/if}
</fieldset>

<style>
 .access{border:0;padding:0;margin:0;min-width:0;display:grid;gap:18px;font-size:14px;overflow-wrap:anywhere}
 section,article{display:grid;gap:10px}
 section{background:var(--color-paper);border:1px solid var(--color-rule);border-radius:12px;padding:16px;min-width:0}
 article{border-top:1px solid var(--color-rule);padding-top:12px}
 form{display:flex;flex-wrap:wrap;gap:8px}
 label{display:flex;align-items:center;gap:6px;flex-wrap:wrap}
 h3,p{margin:0;line-height:1.55}
 p{font-size:13px}
 input:not([type=checkbox]),select,button{background:var(--color-panel);color:inherit;border:1px solid var(--color-rule);border-radius:8px;font:inherit;padding:8px 12px;min-width:0;max-width:100%;box-sizing:border-box}
 input:not([type=checkbox]){flex:1 1 150px}
 button{justify-self:start;cursor:pointer}
 button:hover{border-color:currentColor}
 button.primary{background:var(--color-ink);color:var(--color-paper)}
 code{display:block;user-select:all}
 .policy{display:grid;gap:8px;padding:12px;border:1px solid var(--color-rule);border-radius:10px;min-width:0}
 .policy form{align-items:end;gap:12px}
 .policy label{display:grid;font-size:13px;min-width:0;flex:1 1 160px}
 .policy input[type=number]{width:100%;font-variant-numeric:tabular-nums}
 .policy [role=status]{font-weight:600}
 .application-id{font:13px var(--font-mono);user-select:all}
</style>
