<script lang="ts">
 import {onMount} from 'svelte';
 import {Button} from 'bits-ui';
 import {t} from '../lib/i18n';
 import {EnterpriseError,enterpriseRequest} from '../lib/enterprise-connection';
 import Modal from './ui/Modal.svelte';
 import Input from './ui/Input.svelte';

 type Target={id:string;login:string;session_version:number};
 export let target:Target|undefined=undefined;
 export let onClose:()=>void;
 export let onSuccess:()=>void;
 let current='',password='',confirmation='',busy=false,error='',notice='';
 let sessions:{current:boolean;expires_at:number}[]=[];
 $: title=target?'重置口令':'账号安全';
 $: size=new TextEncoder().encode(password).length;
 async function load(){
  sessions=(await enterpriseRequest<{items:typeof sessions}>('sessions')).items;
 }
 async function run(action:()=>Promise<void>){
  if(busy)return;
  busy=true;error='';notice='';
  try{await action()}
  catch(e){
   if(e instanceof EnterpriseError){
    error=e.code==='conflict'?'账号状态已变化，请关闭并刷新用户列表。':e.message;
   }else error='结果未确认。请核对登录状态或账号版本，不要重复提交。';
  }finally{busy=false}
 }
 function revoke(){
  void run(async()=>{
   await enterpriseRequest('sessions/revoke-others',{});
   await load();
   notice='其他登录已注销';
  });
 }
 function submit(){
  void run(async()=>{
   if(password!==confirmation){error='两次输入的口令不一致';return}
   const values={new_password:password,confirm_password:confirmation};
   const request=target?enterpriseRequest('platform/user/reset-password',{...values,user_id:target.id,expected_version:target.session_version,admin_password:current}):
    enterpriseRequest('password/change',{...values,old_password:current});
   current=password=confirmation='';
   await request;
   onSuccess();
  });
 }
 onMount(()=>{if(!target)void run(load)});
</script>

<Modal label={$t(title)} onClose={()=>{if(!busy)onClose()}}>
 <div class="dialog-head"><h2>{$t(title)}</h2></div>
 <div class="dialog-body security">
  {#if target}
   <strong>{target.login}</strong>
   <p>{$t('请先核实本人身份。重置将注销所有登录、撤销所有 Key 并停用关联任务。冻结状态保持不变。')}</p>
  {:else}
   <div class="sessions">
    <strong>{$t('登录记录')}</strong>
    <Button.Root type="button" class="outline" disabled={busy||sessions.length<2} onclick={revoke}>{$t('注销其他登录')}</Button.Root>
   </div>
   <div class="devices">
    {#each sessions as item}
     <p>{$t(item.current?'当前登录':'其他登录')} · {$t('到期时间')} {new Date(item.expires_at*1000).toLocaleString()}</p>
    {/each}
   </div>
   <strong>{$t('修改口令')}</strong>
   <p>{$t('修改后须重新登录。独立 Key 和后台任务将保留，请核对授权。')}</p>
  {/if}
  <label>{$t(target?'管理员当前口令':'当前口令')}<Input type="password" bind:value={current} autocomplete="current-password" disabled={busy}/></label>
  <label>{$t('新口令（8–1024 字节）')}<Input type="password" bind:value={password} autocomplete="new-password" disabled={busy}/></label>
  <label>{$t('确认新口令')}<Input type="password" bind:value={confirmation} autocomplete="new-password" disabled={busy}/></label>
  {#if error}<p role="alert" class="form-error">{$t(error)}</p>{/if}
  {#if notice}<p role="status">{$t(notice)}</p>{/if}
 </div>
 <div class="dialog-footer">
  <Button.Root type="button" class="outline" disabled={busy} onclick={onClose}>{$t('取消')}</Button.Root>
  <Button.Root type="button" class="primary" disabled={busy||!current||size<8||size>1024||!confirmation} onclick={submit}>{$t(target?'确认重置':'修改口令')}</Button.Root>
 </div>
</Modal>

<style>
 .security,.security label{display:grid;gap:10px}
 .security label{gap:5px}
 .security p{margin:0;line-height:1.55;overflow-wrap:anywhere}
 .sessions{display:flex;align-items:center;justify-content:space-between;gap:8px}
 .devices{max-height:90px;overflow:auto;font-size:13px}
</style>
