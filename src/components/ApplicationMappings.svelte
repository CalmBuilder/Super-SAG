<script context="module" lang="ts">
 export type Mapping = {
  id:string;enabled:string;app:string;name:string;external_id:string;member_id:string;login:string;active:boolean;
 };
</script>

<script lang="ts">
 import {onMount} from 'svelte';
 import {enterpriseRequest as api,type EnterpriseMember,type EnterpriseSession} from '../lib/enterprise-connection';
 import {language,t} from '../lib/i18n';

 export let session:EnterpriseSession;
 export let apps:{name:string;enabled:string|null;mapping_required:boolean}[];
 export let mappings:Mapping[];
 export let refresh:()=>Promise<void>;

 type Audience='rest'|'mcp';
 type Report={enabled:boolean;mapped:boolean;ready:boolean;reason:'ready'|'member_inactive'|'no_permit'};
 let members:EnterpriseMember[]=[];
 let enabled='',member='',external='',busy=false,error='';
 let check:{id:string;aud:Audience;result:Report}|undefined;
 $: en=$language==='en';
 $: selected=apps.find(a=>a.enabled===enabled);
 $: records=mappings.filter(m=>m.enabled===enabled);
 $: available=members.filter(m=>m.state==='active'&&!records.some(r=>r.member_id===m.id));

 function reset(){
  check=undefined;member='';external='';error='';
 }
 async function run(task:()=>Promise<void>){
  if(busy)return;
  busy=true;error='';check=undefined;
  try{await task()}
  catch(e){error=e instanceof Error?$t(e.message):$t('操作失败')}
  finally{busy=false}
 }
 async function loadMembers(){
  members=await api<EnterpriseMember[]>('members',undefined,session);
 }
 onMount(()=>{void run(loadMembers)});

 function link(){
  if(!selected||!member||!external)return;
  if(external.trim()!==external||[...external].length>128){
   error=en?'Enter 1–128 characters without leading or trailing spaces.':'请输入 1 至 128 个字符，首尾不要留空格。';
   return;
  }
  if(!selected.mapping_required&&!confirm(en
   ?'Start requiring employee mappings for this application in this department? Existing requests and grants will expire. Removing all mappings will keep this requirement.'
   :'为本部门的这个应用启用强制映射？已有申请和委托将失效，解除全部映射后仍需按映射接入。'))return;
  void run(async()=>{
   await api('access',{action:'map',enabled,member_id:member,external_id:external},session);
   reset();await refresh();
  });
 }
 function unlink(record:Mapping){
  if(!confirm(en?'Remove this mapping and revoke its requests and grants?':'解除这条映射并撤销关联的申请和委托？'))return;
  void run(async()=>{
   await api('access',{action:'unmap',mapping_id:record.id},session);
   reset();await refresh();
  });
 }
 function diagnose(id:string,aud:Audience){
  void run(async()=>{
   const result=await api<Report>('access',{action:'diagnose',mapping_id:id,audience:aud},session);
   check={id,aud,result};
  });
 }
</script>

<fieldset class="mappings" disabled={busy}>
 <div class="heading">
  <h3>{en?'Employee mappings and checks':'员工映射与联调'}</h3>
  <button type="button" onclick={()=>void run(async()=>{await refresh();await loadMembers()})}>{en?'Refresh members':'刷新成员'}</button>
 </div>
 <p>{en?'Match the employee ID used by the application to one active member of this department.':'将业务应用里的员工编号与本部门的一名有效成员一一对应。'}</p>
 <p>{en?'Department ID':'部门 ID'} <code>{session.tenant_id}</code></p>
 <label>{en?'Enabled application':'已启用应用'}
  <select bind:value={enabled} onchange={reset}>
   <option value="">{en?'Choose an application':'选择应用'}</option>
   {#each apps as app}
    {#if app.enabled}<option value={app.enabled}>{app.name}</option>{/if}
   {/each}
  </select>
 </label>
 {#if selected}
  <p>{selected.mapping_required
    ?(en?'The application must resolve an employee mapping before every request.':'已启用强制映射。每次发起申请前，应用须先查询员工映射。')
    :(en?'The first mapping expires existing requests and grants for this application in this department.':'首次保存映射会使本部门该应用的已有申请和委托失效。')}</p>
  {#if available.length}
   <form onsubmit={e=>{e.preventDefault();link()}}>
    <label>{en?'External employee ID':'外部员工编号'}
     <input bind:value={external} required autocomplete="off" spellcheck="false"/>
    </label>
    <label>{en?'Department member':'部门成员'}
     <select bind:value={member} required>
      <option value="">{en?'Choose a member':'选择成员'}</option>
      {#each available as m}<option value={m.id}>{m.login}</option>{/each}
     </select>
    </label>
    <button type="submit" class="primary" disabled={!member||!external}>{en?'Save mapping':'保存映射'}</button>
   </form>
  {:else}
   <p>{en?'There are no unmapped active members.':'当前没有可映射的有效成员。'}</p>
  {/if}
  {#if records.length}
   <p>{en?'Checks verify current permissions. They do not open files, issue grants or contact the application.':'联调检查当前权限，不读取文件、不签发委托，也不会请求外部应用。'}</p>
   {#each records as record (record.id)}
    <div class="record">
     <div class="pair"><code>{record.external_id}</code><span aria-hidden="true">→</span><strong>{record.login}</strong>
      {#if !record.active}<span>{en?'Inactive':'已失效'}</span>{/if}
     </div>
     <div class="actions">
      <button type="button" onclick={()=>diagnose(record.id,'rest')}>{en?'Check REST':'检查 REST'}</button>
      <button type="button" onclick={()=>diagnose(record.id,'mcp')}>{en?'Check MCP':'检查 MCP'}</button>
      <button type="button" onclick={()=>unlink(record)}>{en?'Remove mapping':'解除映射'}</button>
     </div>
     {#if check?.id===record.id}
      {@const report=check.result}
      <p role="status" class:ready={report.ready}>{check.aud.toUpperCase()} · {report.ready
        ?(en?'Permissions verified. The employee still needs to approve the request.':'权限检查通过，仍需员工确认申请。')
        :report.reason==='member_inactive'
          ?(en?'The member is inactive. Check membership before mapping again.':'成员已失效，请核对部门成员后重新映射。')
          :check.aud==='mcp'
           ?(en?'No eligible directory. Check read access and approval for a managed model.':'暂无可用目录，请核对读取权限及指定模型的转交许可。')
           :(en?'No eligible directory. Check read access and application permissions.':'暂无可用目录，请核对读取权限和目录应用许可。')}</p>
     {/if}
    </div>
   {/each}
  {/if}
 {/if}
 {#if error}<p role="alert" class="form-error">{error}</p>{/if}
</fieldset>

<style>
 .mappings{display:grid;grid-template-columns:minmax(0,1fr);gap:10px;min-width:0;margin:0;padding:16px;border:1px solid var(--color-rule);border-radius:12px;background:var(--color-paper)}
 .heading,.pair,.actions,form{display:flex;gap:8px;align-items:center;flex-wrap:wrap}
 .heading{justify-content:space-between}
 h3,p{margin:0;line-height:1.55}
 p{font-size:13px;color:var(--color-secondary)}
 .form-error{color:var(--color-danger)}
 .ready{color:var(--color-success)}
 code{font:13px var(--font-mono);color:var(--color-ink);user-select:all;overflow-wrap:anywhere}
 label,.record{display:grid;gap:6px;min-width:0}
 form{align-items:flex-end}
 form label{flex:1 1 150px}
 .record{border-top:1px solid var(--color-rule);padding-top:12px}
 .actions{gap:6px}
 input,select,button{min-width:0;max-width:100%;padding:8px 12px;box-sizing:border-box;border:1px solid var(--color-rule);border-radius:8px;background:var(--color-panel);font:inherit;color:inherit}
 button{cursor:pointer}
 button:hover{border-color:var(--color-ink)}
 button.primary{background:var(--color-ink);color:var(--color-paper)}
 button:disabled{opacity:.55;cursor:default}
</style>
