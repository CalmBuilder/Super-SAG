<script lang="ts">
 import {onMount} from 'svelte';
 import {Button} from 'bits-ui';
 import {t} from '../lib/i18n';
 import {enterpriseRequest} from '../lib/enterprise-connection';
 import {requestId} from '../lib/web-connection';
 import Input from './ui/Input.svelte';

 type User={id:string;login:string;enabled:boolean};
 type Tenant={id:string;name:string;state:'active'|'paused'|'provisioning';owner:string|null};
 let users:User[]=[],tenants:Tenant[]=[],name='',owner='',busy=false,loading=true,error='',confirm:Tenant|undefined;
 let pendingId='',active=true;
 async function load(){
  const [nextUsers,nextTenants]=await Promise.all([
   enterpriseRequest<User[]>('platform/users'),enterpriseRequest<Tenant[]>('platform/tenants')
  ]);
  if(active){users=nextUsers;tenants=nextTenants}
 }
 async function run(action:()=>Promise<void>){
  if(busy)return;
  busy=true;error='';
  try{await action()}
  catch(reason){if(active)error=reason instanceof Error?reason.message:String(reason)}
  finally{if(active){busy=false;loading=false}}
 }
 function create(){
  return run(async()=>{
   pendingId ||= requestId();
   await enterpriseRequest('platform/tenants',{tenant_id:pendingId,name:name.trim(),owner});
   pendingId='';name='';owner='';await load();
  });
 }
 function change(tenant:Tenant){
  return run(async()=>{
   await enterpriseRequest('platform/tenant/state',{tenant_id:tenant.id,enabled:tenant.state==='paused'});
   confirm=undefined;await load();
  });
 }
 onMount(()=>{void run(load);return()=>{active=false}});
</script>

<section class="settings-group settings-fields" aria-label={$t('创建租户')}>
 <label class="field-label">{$t('租户名称')}<Input bind:value={name} disabled={busy} oninput={()=>pendingId=''}/></label>
 <label class="field-label">{$t('首位所有者')}
  <select aria-label={$t('首位所有者')} bind:value={owner} disabled={busy} onchange={()=>pendingId=''}>
   <option value="">{$t('请选择账号')}</option>
   {#each users.filter(user=>user.enabled) as user (user.id)}<option value={user.login}>{user.login}</option>{/each}
  </select>
 </label>
 <div class="platform-actions"><Button.Root type="button" class="primary" disabled={busy||!name.trim()||!owner} onclick={create}>{$t('创建租户')}</Button.Root></div>
</section>
<section class="settings-group" aria-label={$t('租户管理')}>
 {#if loading}<div class="setting-row" role="status">{$t('正在读取租户…')}</div>
 {:else if !tenants.length}<div class="setting-row">{$t('暂无租户')}</div>
 {:else}
  {#each tenants as tenant (tenant.id)}
   <div class="setting-row">
    <div><strong>{tenant.name}</strong><p>{$t(tenant.state==='active'?'已启用':tenant.state==='paused'?'已暂停':'正在开通')} · {$t('所有者')} {tenant.owner??'—'}</p></div>
    <Button.Root type="button" class="outline" disabled={busy||tenant.state==='provisioning'} onclick={()=>tenant.state==='active'?confirm=tenant:void change(tenant)}>{$t(tenant.state==='active'?'暂停':'恢复')}</Button.Root>
   </div>
  {/each}
 {/if}
 {#if confirm}
  <div class="setting-row" role="group" aria-label={$t('确认暂停租户')}>
   <span>{$t('确认暂停租户 {value0}？',{value0:confirm.name})}</span>
   <Button.Root type="button" disabled={busy} onclick={()=>confirm=undefined}>{$t('取消')}</Button.Root>
   <Button.Root type="button" class="primary" disabled={busy} onclick={()=>change(confirm!)}>{$t('确认暂停')}</Button.Root>
  </div>
 {/if}
 {#if error}<p class="form-error platform-error" role="alert">{$t(error)}</p>{/if}
</section>

<style>
 select{width:100%;min-width:0;padding:9px 12px}
 .platform-actions{display:flex;justify-content:flex-end}
 .platform-error{padding:0 16px 16px}
</style>
