<script lang="ts">
 import Handover from './Handover.svelte';
 import {onMount} from 'svelte';
 import {Button} from 'bits-ui';
 import {t} from '../lib/i18n';
 import {
  enterpriseAdministration, enterpriseMembership, notifyEnterpriseSessionChanged, handoverError,
  type EnterpriseMember, type EnterpriseSession,
 } from '../lib/enterprise-connection';

 export let aclVersion:number|null=null;
 let review='';
 const roles={owner:'所有者',admin:'管理员',member:'成员'};
 let members:EnterpriseMember[]=[];
 let self=enterpriseMembership();
 let login='',error='',busy=false;
 let confirm:{member:EnterpriseMember;action:'owner'|'remove'}|null=null;
 let version:number|undefined;
 function prepare(member:EnterpriseMember,action:'owner'|'remove'){
  error='';review='';version=undefined;
  confirm={member,action};
 }
 function checked(snapshot:{acl_version:number;state:string;role:string}){
  if(!confirm)return;
  const expected=confirm.action==='owner'?self:confirm.member;
  if(expected?.state!==snapshot.state||expected.role!==snapshot.role){
   confirm=null;
   void run(async()=>{await load();error='信息已变化，请重新打开并核对。'});
   return;
  }
  version=snapshot.acl_version;
 }
 let active=true;
 async function load(){
  const result=await enterpriseAdministration<EnterpriseMember[]>('members');
  if(active){members=result;review='';confirm=null}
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
   const acl_version=action==='owner'||action==='remove'?version:member.acl_version;
   confirm=null;
   let next:EnterpriseSession;
   try{
    next=await enterpriseAdministration<EnterpriseSession>('member',{member_id:member.id,action,acl_version});
   }catch(reason){
    notifyEnterpriseSessionChanged();
    await load();
    error=handoverError(reason);
    return;
   }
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
   {#if member.id===self?.member_id||self?.role==='owner'||member.role==='member'}
    <Button.Root type="button" class="outline" disabled={busy} aria-expanded={review===member.id}
     onclick={()=>{review=review===member.id?'':member.id;confirm=null}}>{$t(review===member.id?'收起清单':'交接清单')}</Button.Root>
   {/if}
   {#if member.id!==self?.member_id&&member.role!=='owner'}
    {#if self?.role==='owner'&&member.state==='active'}
     <Button.Root type="button" class="outline" disabled={busy}
      onclick={()=>change(member,member.role==='admin'?'member':'admin')}>{$t(member.role==='admin'?'设为成员':'设为管理员')}</Button.Root>
     <Button.Root type="button" class="outline" disabled={busy} onclick={()=>prepare(member,'owner')}>{$t('交接所有权')}</Button.Root>
    {/if}
    {#if self?.role==='owner'||member.role==='member'}
     <Button.Root type="button" class="outline" disabled={busy} onclick={()=>prepare(member,'remove')}>{$t(member.state==='invited'?'撤回邀请':'移除')}</Button.Root>
    {/if}
   {/if}
  </div>
  {#if review===member.id}
   {#key aclVersion}<Handover target={{member_id:member.id}}/>{/key}
  {:else if confirm?.member.id===member.id&&self}
   {#key confirm}
    <Handover mine={confirm.action==='owner'} target={{member_id:confirm.action==='owner'?self.member_id:member.id}} onMember={checked}/>
    <div class="member-row" role="group" aria-label={$t('确认成员操作')}>
     <span>{member.login} · {$t(confirm.action==='owner'?'你将成为管理员，目录管理权保持不变。':member.state==='invited'?'撤回邀请':'将撤销本部门的直接授权和 Key，停止任务。')}</span>
     <Button.Root type="button" disabled={busy} onclick={()=>confirm=null}>{$t('取消')}</Button.Root>
     <Button.Root type="button" class="primary" disabled={busy||!version} onclick={()=>change(member,confirm!.action)}>{$t('确认')}</Button.Root>
    </div>
   {/key}
  {/if}
 {/each}
 {#if error}<p class="form-error" role="alert">{$t(error)}</p>{/if}
</section>

<style>
 .member-row{display:flex;flex-wrap:wrap;align-items:center;gap:8px;padding:12px}
 .member-row>span,.member-row>input{flex:1;min-width:120px;overflow-wrap:anywhere}
 input{padding:8px}
</style>
