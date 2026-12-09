<script lang="ts">
 import {onMount} from 'svelte';
 import {Button} from 'bits-ui';
 import {t} from '../lib/i18n';
 import {enterpriseRequest} from '../lib/enterprise-connection';
 import Input from './ui/Input.svelte';

 type User={id:string;login:string;enabled:boolean;is_system_admin:boolean};
 let users:User[]=[],login='',password='',busy=false,loading=true,error='',confirm:User|undefined;
 let active=true;
 async function load(){
  const next=await enterpriseRequest<User[]>('platform/users');
  if(active)users=next;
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
   login='';password='';await load();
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
 <div class="platform-actions"><Button.Root type="button" class="primary" disabled={busy||!login.trim()||password.length<8} onclick={create}>{$t('开通用户')}</Button.Root></div>
</section>
<section class="settings-group" aria-label={$t('用户管理')}>
 {#if loading}<div class="setting-row" role="status">{$t('正在读取用户…')}</div>
 {:else if !users.length}<div class="setting-row">{$t('暂无用户')}</div>
 {:else}
  {#each users as user (user.id)}
   <div class="setting-row">
    <div><strong>{user.login}</strong><p>{$t(user.enabled?'已启用':'已冻结')}{user.is_system_admin?' · '+$t('系统管理员'):''}</p></div>
    <Button.Root type="button" class="outline" disabled={busy} onclick={()=>user.enabled?confirm=user:void change(user)}>{$t(user.enabled?'冻结':'解冻')}</Button.Root>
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

<style>
 .platform-actions{display:flex;justify-content:flex-end}
 .platform-error{padding:0 16px 16px}
</style>
