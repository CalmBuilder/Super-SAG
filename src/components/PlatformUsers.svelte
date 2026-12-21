<script lang="ts">
 import {onMount} from 'svelte';
 import {Button} from 'bits-ui';
 import {t} from '../lib/i18n';
 import {enterpriseRequest} from '../lib/enterprise-connection';
 import AccountSecurity from './AccountSecurity.svelte';
 import Input from './ui/Input.svelte';

 type User={session_version:number;id:string;login:string;enabled:boolean;is_system_admin:boolean};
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
  if(active){users=next;me=self.login}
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
   login='';password='';notice='请通过受控渠道交付口令，并提醒本人尽快修改。';await load();
  });
 }
 function change(user:User){
  return run(async()=>{
   await enterpriseRequest('platform/user/state',{login:user.login,enabled:!user.enabled});
   confirm=undefined;await load();
  });
 }
 onMount(()=>{void run(load);return()=>{active=false}});
</script>

<section class="settings-group settings-fields" aria-label={$t('开通用户')}>
 <label class="field-label">{$t('账号')}<Input bind:value={login} autocomplete="off" disabled={busy}/></label>
 <label class="field-label">{$t('初始口令')}<Input type="password" bind:value={password} autocomplete="new-password" disabled={busy}/></label>
 <div class="platform-actions"><Button.Root type="button" class="primary" disabled={busy||!login.trim()||new TextEncoder().encode(password).length<8} onclick={create}>{$t('开通用户')}</Button.Root></div>
</section>
<section class="settings-group" aria-label={$t('用户管理')}>
 {#if notice}<p class="setting-row" role="status">{$t(notice)}</p>{/if}
 {#if loading}<div class="setting-row" role="status">{$t('正在读取用户…')}</div>
 {:else if !users.length}<div class="setting-row">{$t('暂无用户')}</div>
 {:else}
  {#each users as user (user.id)}
   <div class="setting-row">
    <div><strong>{user.login}</strong><p>{$t(user.enabled?'已启用':'已冻结')}{user.is_system_admin?' · '+$t('系统管理员'):''}</p></div>
    <div class="platform-actions">
    {#if user.login!==me}<Button.Root type="button" class="outline" disabled={busy} onclick={()=>{notice='';reset=user}}>{$t('重置口令')}</Button.Root>{/if}
    <Button.Root type="button" class="outline" disabled={busy} onclick={()=>user.enabled?confirm=user:void change(user)}>{$t(user.enabled?'冻结':'解冻')}</Button.Root></div>
   </div>
  {/each}
 {/if}
 {#if confirm}
  <div class="setting-row" role="group" aria-label={$t('确认冻结用户')}>
   <span>{$t('确认冻结账号 {value0}？',{value0:confirm.login})}</span>
   <Button.Root type="button" disabled={busy} onclick={()=>confirm=undefined}>{$t('取消')}</Button.Root>
   <Button.Root type="button" class="primary" disabled={busy} onclick={()=>change(confirm!)}>{$t('确认冻结')}</Button.Root>
  </div>
 {/if}
 {#if error}<p class="form-error platform-error" role="alert">{$t(error)}</p>{/if}
</section>

{#if reset}<AccountSecurity target={reset} onClose={()=>closeReset(false)} onSuccess={()=>closeReset(true)}/>{/if}

<style>
 .platform-actions{display:flex;gap:6px;flex-wrap:wrap;justify-content:flex-end}
 .platform-error{padding:0 16px 16px}
</style>
