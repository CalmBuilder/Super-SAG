<script lang="ts">
 import {onMount} from 'svelte';
 import {Button} from 'bits-ui';
 import {t} from '../lib/i18n';
 import {
  enterpriseAdministration, enterpriseMembership, notifyEnterpriseSessionChanged,
  type EnterpriseMember, type EnterpriseSession,
 } from '../lib/enterprise-connection';

 const roles={owner:'所有者',admin:'管理员',member:'成员'};
 let members:EnterpriseMember[]=[];
 let self=enterpriseMembership();
 let login='',error='',busy=false;
 let confirm:{member:EnterpriseMember;action:string}|null=null;
 let active=true;
 async function load(){
  const result=await enterpriseAdministration<EnterpriseMember[]>('members');
  if(active)members=result;
 }
 async function run(action:()=>Promise<void>){
  if(busy)return;
  busy=true;error='';
  try{await action()}
  catch(reason){if(active)error=reason instanceof Error?reason.message:String(reason)}
  finally{if(active)busy=false;}
 }
 function invite(){
  return run(async()=>{
   await enterpriseAdministration('invite',{login:login.trim()});
   login='';await load();
  });
 }
 function change(member:EnterpriseMember,action:string){
  return run(async()=>{
   const next=await enterpriseAdministration<EnterpriseSession>('member',{member_id:member.id,action});
   confirm=null;
   self=next.memberships.find(entry=>entry.member_id===next.member_id);
   notifyEnterpriseSessionChanged();
   if(self&&self.role!=='member')await load();
   else members=[];
  });
 }
 onMount(()=>{void run(load);return()=>{active=false}});
</script>

<section aria-label={$t('成员管理')} class="settings-group">
 <div class="member-row">
  <label for="tenant-invite">{$t('邀请已有账号')}</label>
  <input id="tenant-invite" bind:value={login} disabled={busy} onkeydown={event=>{
   if(event.key==='Enter'){event.preventDefault();if(login.trim())void invite();}
  }}/>
  <Button.Root type="button" class="outline" disabled={busy||!login.trim()} onclick={invite}>{$t('发送邀请')}</Button.Root>
 </div>
 {#each members as member (member.id)}
  <div class="member-row">
   <span>{member.login} · {$t(member.state==='invited'?'待确认':roles[member.role])}</span>
   {#if member.id!==self?.member_id&&member.role!=='owner'}
    {#if self?.role==='owner'&&member.state==='active'}
     <Button.Root type="button" class="outline" disabled={busy}
      onclick={()=>change(member,member.role==='admin'?'member':'admin')}>{$t(member.role==='admin'?'设为成员':'设为管理员')}</Button.Root>
     <Button.Root type="button" class="outline" disabled={busy} onclick={()=>confirm={member,action:'owner'}}>{$t('交接所有权')}</Button.Root>
    {/if}
    {#if self?.role==='owner'||member.role==='member'}
     <Button.Root type="button" class="outline" disabled={busy} onclick={()=>confirm={member,action:'remove'}}>{$t('移除')}</Button.Root>
    {/if}
   {/if}
  </div>
 {/each}
 {#if confirm}
  <div class="member-row" role="group" aria-label={$t('确认成员操作')}>
   <span>{confirm.member.login} · {$t(confirm.action==='owner'?'交接所有权':'移除成员')}</span>
   <Button.Root type="button" disabled={busy} onclick={()=>confirm=null}>{$t('取消')}</Button.Root>
   <Button.Root type="button" class="primary" disabled={busy} onclick={()=>change(confirm!.member,confirm!.action)}>{$t('确认')}</Button.Root>
  </div>
 {/if}
 {#if error}<p class="form-error" role="alert">{$t(error)}</p>{/if}
</section>

<style>
 .member-row{display:flex;flex-wrap:wrap;align-items:center;gap:8px;padding:12px}
 .member-row>span,.member-row>input{flex:1;min-width:120px;overflow-wrap:anywhere}
 input{padding:8px}
</style>
