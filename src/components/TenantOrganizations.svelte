<script lang="ts">
 import {onMount} from 'svelte';
 import {Button} from 'bits-ui';
 import {t} from '../lib/i18n';
 import {icon} from '../lib/icons';
 import {requestId} from '../lib/web-connection';
 import {enterpriseAdministration as api,EnterpriseError,type Membership} from '../lib/enterprise-connection';
 import Input from './ui/Input.svelte';
 import Select from './ui/Select.svelte';
 import Switch from './ui/Switch.svelte';

 export let member:Membership;
 export let manager:boolean;
 type Role='viewer'|'editor'|'admin';
 type Company={id:string;name:string;version:number;require_approval:boolean;invite_code_expires_at?:number|null};
 type Organization=Company&{owner_tenant_id:string;role:Role};
 type Department={id:string;tenant_id:string;name:string;role:Role};
 type Application={id:string;tenant_id:string;name:string;requested_role:Role};
 type Issued={organization:Organization;invite_code?:string};
 const roleLabels={viewer:'只读',editor:'编辑',admin:'管理员'};
 $:roles=Object.entries(roleLabels).map(([value,key])=>({value,label:$t(key)}));

 let list:Organization[]=[],selected='',departments:Department[]=[],pending:Application[]=[];
 let form:'create'|'join'|null=null,company='',operation='',input='',issued='',preview:Company|undefined;
 let requested:Role='viewer',choices:Record<string,Role>={};
 let confirm='';
 let busy=false,live=true,error='',notice='';
 $:org=list.find(item=>item.id===selected);
 $:admin=manager&&org?.role==='admin';
 $:base='organizations/'+selected;

 function resetForm(){
  input='';company='';operation='';preview=undefined;form=null;requested='viewer';
 }
 function clearDetails(){
  confirm='';issued='';departments=[];pending=[];choices={};
 }
 async function load(preferred=selected){
  clearDetails();
  const next=await api<Organization[]>('organizations');
  if(!live)return;
  list=next;
  const current=next.find(o=>o.id===preferred)??next[0];
  selected=current?.id??'';
  if(!manager||!current)return;
  const path='organizations/'+current.id;
  const members=await api<{members:Department[];version:number}>(path+'/members');
  const reviews=current.role==='admin'
   ?await api<{requests:Application[];version:number}>(path+'/join-requests'):undefined;
  if(!live)return;
  if(members.version!==current.version||reviews&&reviews.version!==current.version)
   throw new EnterpriseError(409,'组织信息已更新或操作冲突，请刷新后重新确认。','conflict');
  departments=members.members;
  pending=reviews?.requests??[];
  for(const item of departments)choices[item.id]=item.role;
  for(const item of pending)choices[item.id]=item.requested_role;
 }
 async function run(action:()=>Promise<void>){
  if(busy)return;
  busy=true;error='';notice='';
  try{await action()}
  catch(reason){
   if(!live)return;
   if(reason instanceof EnterpriseError&&[403,404,409].includes(reason.status)){
    clearDetails();preview=undefined;
    error=reason.status===409?'组织信息已更新或操作冲突，请刷新后重新确认。':
     reason.status===404?'组织不可见或邀请码无效。':reason.message;
    if(reason.status===403||!form){list=[];selected=''}
   }else error=reason instanceof Error?reason.message:String(reason);
  }finally{if(live)busy=false}
 }
 function refresh(id=selected){
  resetForm();
  return run(()=>load(id));
 }
 function create(){
  return run(async()=>{
   operation ||= requestId();
   const reply=await api<Issued>('organizations',{operation_id:operation,name:company.trim()});
   if(!live)return;
   resetForm();
   await load(reply.organization.id);
   if(live)issued=reply.invite_code??'';
  });
 }
 function join(target:Company){
  return run(async()=>{
   const data={invite_code:input.trim(),organization_id:target.id,version:target.version};
   if(target.require_approval)await api('organizations/join-request',{...data,role:requested});
   else await api('organizations/join',data);
   if(!live)return;
   resetForm();
   notice=target.require_approval?'加入申请已提交。':'已加入组织。';
   await load(target.id);
  });
 }
 function update(suffix:string,body:Record<string,unknown>,method?:'PUT'|'DELETE'){
  const current=org;
  if(!current)return;
  return run(async()=>{
   const deleting=method==='DELETE';
   const response=await api<Partial<Issued>>(base+suffix+(deleting?'?version='+current.version:''),
    deleting?undefined:{...body,version:current.version},method);
   if(!live)return;
   await load(current.id);
   if(live)issued=response.invite_code??'';
  });
 }
 onMount(()=>{void refresh();return()=>{live=false;clearDetails();resetForm()}});
</script>

<header class="settings-page-heading">
 <h2>{$t('组织')}</h2>
 <div class="org-actions">
 <Button.Root type="button" class="outline" disabled={busy} onclick={()=>refresh()}>{@html icon('refresh')}{$t('刷新')}</Button.Root>
 {#if manager}
  <Button.Root type="button" class="outline" disabled={busy} onclick={()=>{resetForm();issued='';form='join';confirm='';error='';notice=''}}>{$t('加入组织')}</Button.Root>
  <Button.Root type="button" class="primary" disabled={busy} onclick={()=>{resetForm();issued='';form='create';confirm='';error='';notice=''}}>{@html icon('plus')}{$t('创建组织')}</Button.Root>
 {/if}
 </div>
</header>
{#if error}<p class="form-error" role="alert">{$t(error)}</p>{/if}
{#if notice}<p class="settings-help" role="status">{$t(notice)}</p>{/if}
{#if form&&manager}
 <section class="settings-group settings-fields">
  {#if form==='create'}
   <label class="field-label">{$t('公司名称')}<Input bind:value={company} disabled={busy} oninput={()=>operation=''}/></label>
   <p class="settings-help">{$t('牵头部门')} · {member.name}</p>
  {:else}
   <label class="field-label">{$t('邀请码')}<Input bind:value={input} disabled={busy} autocomplete="off" spellcheck={false} oninput={()=>preview=undefined}/></label>
   {#if preview}
    <p>{member.name} → <strong>{preview.name}</strong> · {$t(preview.require_approval?'需要审批':'直接加入')}</p>
    {#if preview.require_approval}
     <label class="field-label">{$t('申请角色')}<Select items={roles} label={$t('申请角色')} value={requested} onValueChange={v=>requested=v as Role} disabled={busy}/></label>
    {/if}
   {/if}
  {/if}
  <div class="org-actions">
   <Button.Root type="button" class="outline" disabled={busy} onclick={resetForm}>{$t('取消')}</Button.Root>
   {#if form==='create'}
    <Button.Root type="button" class="primary" disabled={busy||!company.trim()||[...company.trim()].length>255} onclick={create}>{$t('确认创建')}</Button.Root>
   {:else if preview}
    <Button.Root type="button" class="primary" disabled={busy} onclick={()=>join(preview!)}>{$t(preview.require_approval?'提交申请':'确认加入')}</Button.Root>
   {:else}
    <Button.Root type="button" class="primary" disabled={busy||!input.trim()} onclick={()=>run(async()=>{preview=await api<Company>('organizations/preview',{invite_code:input.trim()})})}>{$t('预览')}</Button.Root>
   {/if}
  </div>
 </section>
{:else if org}
 <section class="settings-group">
  <div class="setting-row">
   <div><strong>{org.name}</strong><p>{member.name} · {$t(roleLabels[org.role])} · {$t('组织角色不改变目录权限。')}</p></div>
   {#if list.length>1}
    <Select label={$t('组织')} items={list.map(o=>({value:o.id,label:o.name}))} value={selected} disabled={busy} onValueChange={v=>refresh(v)}/>
   {/if}
  </div>
  {#if admin}
   <div class="setting-row">
    <strong>{$t('加入需要审批')}</strong>
    <Switch checked={org.require_approval} label={$t('加入需要审批')} disabled={busy} onCheckedChange={v=>update('',{require_approval:v},'PUT')}/>
   </div>
   <div class="setting-row">
    <div><strong>{$t('邀请码')}</strong>
     {#if issued}<p role="status"><code>{issued}</code> · {$t('仅显示一次')}</p>{/if}
     {#if org.invite_code_expires_at}<p>{$t('到期时间')} · {new Date(org.invite_code_expires_at*1000).toLocaleString()}</p>{/if}
    </div>
    <Button.Root type="button" class="outline" disabled={busy} onclick={()=>update('/invite-code',{})}>{$t('重新发码')}</Button.Root>
   </div>
  {/if}
 </section>
 {#if admin&&pending.length}
  <h3 class="settings-section-title">{$t('加入申请')}</h3>
  <section class="settings-group">
   {#each pending as request (request.id)}
    <div class="setting-row">
     <div><strong>{request.name}</strong><p>{$t('申请角色')} · {$t(roleLabels[request.requested_role])}</p></div>
     <div class="org-actions">
      <span>{$t('最终角色')}</span>
      <Select label={$t('最终角色')} items={roles} value={choices[request.id]} disabled={busy} onValueChange={v=>choices[request.id]=v as Role}/>
      <Button.Root type="button" class="outline" disabled={busy} onclick={()=>update('/join-requests/'+request.id+'/review',{approved:false},'PUT')}>{$t('拒绝')}</Button.Root>
      <Button.Root type="button" class="primary" disabled={busy} onclick={()=>update('/join-requests/'+request.id+'/review',{approved:true,role:choices[request.id]},'PUT')}>{$t('批准')}</Button.Root>
     </div>
    </div>
   {/each}
  </section>
 {/if}
 {#if manager&&departments.length}
  <h3 class="settings-section-title">{$t('部门')}</h3>
  <section class="settings-group">
   {#each departments as dept (dept.id)}
    <div class="setting-row">
     <div><strong>{dept.name}</strong><p>{$t(roleLabels[dept.role])}{dept.tenant_id===org.owner_tenant_id?' · '+$t('牵头部门'):''}</p></div>
     {#if dept.tenant_id!==org.owner_tenant_id}
      {#if confirm===dept.tenant_id}
       <div class="org-actions" role="group" aria-label={$t('确认')}>
        <span>{$t(dept.tenant_id===member.tenant_id?'退出组织':'移除部门')} · {dept.name}</span>
        <Button.Root type="button" class="outline" disabled={busy} onclick={()=>confirm=''}>{$t('取消')}</Button.Root>
        <Button.Root type="button" class="primary" disabled={busy} onclick={()=>dept.tenant_id===member.tenant_id?update('/leave',{}):update('/members/'+dept.tenant_id,{},'DELETE')}>{$t('确认')}</Button.Root>
       </div>
      {:else if dept.tenant_id===member.tenant_id}
       <Button.Root type="button" class="outline" disabled={busy} onclick={()=>confirm=dept.tenant_id}>{$t('退出组织')}</Button.Root>
      {:else if admin}
       <div class="org-actions">
        <Select label={$t('组织角色')} items={roles} value={choices[dept.id]} disabled={busy} onValueChange={v=>choices[dept.id]=v as Role}/>
        <Button.Root type="button" class="outline" disabled={busy||dept.role===choices[dept.id]} onclick={()=>update('/members/'+dept.tenant_id,{role:choices[dept.id]},'PUT')}>{$t('保存')}</Button.Root>
        <Button.Root type="button" class="outline" disabled={busy} onclick={()=>confirm=dept.tenant_id}>{$t('移除部门')}</Button.Root>
       </div>
      {/if}
     {/if}
    </div>
   {/each}
  </section>
 {/if}
{:else if !busy&&!error}
 <section class="settings-group"><div class="setting-row"><p>{$t('当前部门尚未加入组织。')}</p></div></section>
{/if}

<style>
 .org-actions{display:flex;align-items:center;flex-wrap:wrap;justify-content:flex-end;gap:8px;font-size:var(--text-ui)}
 .settings-page-heading .org-actions{margin-left:auto}
 .setting-row{flex-wrap:wrap}
 .form-error,.settings-help{margin:8px 0 14px}
 code{font-size:15px;user-select:all;color:var(--color-ink)}
</style>
