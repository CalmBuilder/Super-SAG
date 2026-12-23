<script lang="ts">
 import Handover from './Handover.svelte';
 import {onMount} from 'svelte';
 import {Button} from 'bits-ui';
 import {t} from '../lib/i18n';
 import {enterpriseRequest,handoverError} from '../lib/enterprise-connection';
 import AccountSecurity from './AccountSecurity.svelte';
 import Input from './ui/Input.svelte';

 type User={session_version:number;id:string;login:string;enabled:boolean;is_system_admin:boolean};
 export let creating=false;
 let review='';
 let users:User[]=[],login='',password='',busy=false,loading=true,error='',confirm:User|undefined;
 let active=true,me='',notice='';
 let reset:User|undefined;
 function closeReset(done:boolean){
  reset=undefined;
  if(done)notice='请通过受控渠道交付口令，并提醒本人尽快修改。';
  void run(load);
 }
 async function load(){
  const next=await enterpriseRequest<User[]>('platform/users');
  const self=await enterpriseRequest<{login:string}>('session');
  if(active){users=next;me=self.login;review='';confirm=undefined}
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
   await enterpriseRequest('platform/users',{login:login.trim(),password});
   creating=false;login='';password='';notice='请通过受控渠道交付口令，并提醒本人尽快修改。';await load();
  });
 }
 let ready=false;
 function checked(row:{session_version:number;enabled:boolean}){
  if(!confirm)return;
  if(row.session_version!==confirm.session_version||row.enabled!==confirm.enabled){
   confirm=undefined;
   void run(async()=>{await load();error='信息已变化，请重新打开并核对。'});
   return;
  }
  ready=true;
 }
 function change(user:User){
  return run(async()=>{
   confirm=undefined;
   try{
    await enterpriseRequest('platform/user/state',{login:user.login,enabled:!user.enabled,session_version:user.session_version});
   }catch(reason){error=handoverError(reason)}
   await load();
   if(active)review=user.id;
  });
 }
 onMount(()=>{void run(load);return()=>{active=false}});
</script>

{#if creating}
<section class="settings-group settings-fields" aria-label={$t('开通用户')}>
 <label class="field-label">{$t('账号')}<Input bind:value={login} autocomplete="off" disabled={busy}/></label>
 <label class="field-label">{$t('初始口令')}<Input type="password" bind:value={password} autocomplete="new-password" disabled={busy}/></label>
 <div class="platform-actions">
  <Button.Root type="button" class="outline" disabled={busy} onclick={()=>{creating=false;login='';password='';error=''}}>{$t('取消')}</Button.Root>
  <Button.Root type="button" class="primary"  disabled={busy||!login.trim()||new TextEncoder().encode(password).length<8} onclick={create}>{$t('开通用户')}</Button.Root></div>
</section>
{/if}
<section class="settings-group" aria-label={$t('用户管理')}>
 {#if notice}<p class="setting-row" role="status">{$t(notice)}</p>{/if}
 {#if loading}<div class="setting-row" role="status">{$t('正在读取用户…')}</div>
 {:else if !users.length}<div class="setting-row">{$t('暂无用户')}</div>
 {:else}
  {#each users as user (user.id)}
   <div class="setting-row">
    <div><strong>{user.login}</strong><p>{$t(user.enabled?'已启用':'已冻结')}{user.is_system_admin?' · '+$t('系统管理员'):''}</p></div>
    <div class="platform-actions">
    <Button.Root type="button" class="outline" disabled={busy} aria-expanded={review===user.id}
     onclick={()=>{review=review===user.id?'':user.id;confirm=undefined}}>{$t(review===user.id?'收起清单':'交接清单')}</Button.Root>
    {#if user.login!==me}<Button.Root type="button" class="outline" disabled={busy} onclick={()=>{notice='';confirm=undefined;reset=user}}>{$t('重置口令')}</Button.Root>{/if}
    <Button.Root type="button" class="outline" disabled={busy||user.login===me||confirm?.id===user.id} onclick={()=>{error='';review='';ready=false;confirm=user}}>{$t(user.enabled?'冻结':'解冻')}</Button.Root></div>
   </div>
   {#if review===user.id}
    <Handover target={{user_id:user.id}}/>
   {:else if confirm?.id===user.id}
    <Handover target={{user_id:user.id}} onAccount={checked}/>
    <div class="setting-row" role="group" aria-label={$t(user.enabled?'确认冻结用户':'确认解冻')}>
     <span>{user.enabled?$t('确认冻结账号 {value0}？',{value0:user.login}):user.login} · {$t('冻结保留部门身份和授权，解冻后原权限可用。')}</span>
     <div class="platform-actions">
      <Button.Root type="button" disabled={busy} onclick={()=>confirm=undefined}>{$t('取消')}</Button.Root>
      <Button.Root type="button" class="primary" disabled={busy||!ready} onclick={()=>change(user)}>{$t(user.enabled?'确认冻结':'确认解冻')}</Button.Root>
     </div>
    </div>
   {/if}
  {/each}
 {/if}
 {#if error}<p class="form-error platform-error" role="alert">{$t(error)}</p>{/if}
</section>

{#if reset}<AccountSecurity target={reset} onClose={()=>closeReset(false)} onSuccess={()=>closeReset(true)}/>{/if}

<style>
 .platform-actions{display:flex;gap:6px;flex-wrap:wrap;justify-content:flex-end}
 .platform-error{padding:0 16px 16px}
</style>
