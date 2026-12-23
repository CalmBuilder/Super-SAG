<script lang="ts">
 import {onMount} from 'svelte';
 import {Button} from 'bits-ui';
 import {t} from '../lib/i18n';
 import {icon} from '../lib/icons';
 import FolderSharing from './FolderSharing.svelte';
 let sharing=false;
 import FolderAccessDetails from './FolderAccessDetails.svelte';
 import DirectoryAccess from './DirectoryAccess.svelte';
 import {enterpriseAdministration,enterpriseCanConfigure,EnterpriseError,notifyEnterpriseSessionChanged,type EnterpriseFolder} from '../lib/enterprise-connection';
 import Switch from './ui/Switch.svelte';

 type Policy={restrict_original_downloads:boolean;acl_version:number};
 let policy:Policy|undefined,saving=false,policyError='';
 async function changePolicy(next:boolean){
  if(!policy||saving||loading)return;
  const signal=request?.signal;
  saving=true;policyError='';
  try{
   const updated=await enterpriseAdministration<Policy>('download-policy',{...policy,restrict_original_downloads:next},undefined,signal);
   if(!signal?.aborted)policy=updated;
   notifyEnterpriseSessionChanged();
  }catch(reason){
   if(signal?.aborted)return;
   policyError=reason instanceof EnterpriseError&&reason.status===409?'信息已变化，请重新打开并核对。':reason instanceof Error?reason.message:String(reason);
   await load();
   notifyEnterpriseSessionChanged();
  }finally{saving=false}
 }

 let all:EnterpriseFolder[]=[],target:EnterpriseFolder|undefined,error='',loading=true;
 export let aclVersion:number|null;
 let loadedVersion=aclVersion,expanded='';
 let request:AbortController|undefined;
 $:if(!target&&!sharing&&loadedVersion!==aclVersion)void load();
 function location(folder:EnterpriseFolder){
  const names=[folder.name];
  let parent=folder.parent_id;
  while(parent){
   const next=all.find(item=>item.id===parent);
   if(!next)break;
   names.unshift(next.name);
   parent=next.parent_id;
  }
  return names.join(' / ');
 }
 async function load(){
  request?.abort();
  const controller=request=new AbortController();
  loadedVersion=aclVersion;
  loading=true;error='';expanded='';policy=undefined;
  try{
   const rows=await enterpriseAdministration<EnterpriseFolder[]>('folders',undefined,undefined,controller.signal);
   if(controller.signal.aborted)return;
   all=rows;
   if(enterpriseCanConfigure()){
    const current=await enterpriseAdministration<Policy>('download-policy',undefined,undefined,controller.signal);
    if(!controller.signal.aborted)policy=current;
   }
  }catch(reason){
   if(!controller.signal.aborted&&!(reason instanceof EnterpriseError&&reason.status===403))error=reason instanceof Error?reason.message:String(reason)
  }
  finally{if(!controller.signal.aborted)loading=false}
 }
 onMount(()=>{void load();return ()=>request?.abort()});
</script>

{#if sharing}
 <FolderSharing onBack={()=>{sharing=false;void load()}}/>
{:else if target}
 <DirectoryAccess mode="permissions" inlineTitle={location(target)} folder={target} onClose={()=>target=undefined} onChanged={load}/>
{:else}
<section class="settings-group" aria-label={$t('目录授权')}>
 {#if !loading&&!error&&(policy||all.some(f=>f.level===3))}
  <div class="setting-row">
   <div><strong>{$t('公司共享')}</strong><p>{$t('向组织内其他部门共享只读资料，或核对和撤回共享。')}</p></div>
   <Button.Root class="outline" disabled={saving} onclick={()=>sharing=true}>{@html icon('network')}{$t('管理共享')}</Button.Root>
  </div>
 {/if}
 {#if policy}
  <div class="setting-row">
   <div><strong>{$t('仅编辑及以上可下载原件')}</strong>
    <p>{$t('只读成员仍可阅读正文、搜索和问答，不能下载原件或查看原图。更改可能中断正在进行的请求。')}</p>
   </div>
   <Switch label={$t('仅编辑及以上可下载原件')} checked={policy.restrict_original_downloads} disabled={saving||loading} onCheckedChange={changePolicy}/>
  </div>
 {/if}
 {#if policyError}<p role="alert" class="form-error">{$t(policyError)}</p>{/if}
 {#if loading}<p role="status">{$t('正在连接…')}</p>
 {:else if error}<p class="form-error" role="alert">{$t(error)}</p>
 {:else if !all.length}<p>{$t('当前部门暂无可访问的目录。')}</p>
 {:else}
  {#each all as folder (folder.id)}
   <div class="setting-row folder-row">
    <div class="folder-name">
     <strong>{location(folder)}</strong>
     <p>{$t('我的权限')} · {$t(['无','只读','编辑','管理'][folder.level])} · {$t(folder.custom?'本目录授权':'继承上级目录')}</p>
    </div>
    <div class="folder-actions">
     <Button.Root type="button" class="outline" aria-expanded={expanded===folder.id}
      onclick={()=>expanded=expanded===folder.id?'':folder.id}>{$t('权限来源')}</Button.Root>
     {#if folder.level===3}
      <Button.Root type="button" class="outline" onclick={()=>target=folder}>{@html icon('settings')}{$t('目录授权')}</Button.Root>
     {/if}
    </div>
   </div>
   {#if expanded===folder.id}<FolderAccessDetails {folder}/>{/if}
  {/each}
 {/if}
</section>
{/if}

<style>
 .folder-row{flex-wrap:wrap}
 .folder-name{flex:1 1 180px;overflow-wrap:anywhere}
 .folder-actions{display:flex;gap:8px;flex-wrap:wrap}
</style>
