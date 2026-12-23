<script lang="ts">
 import {onMount} from 'svelte';
 import {Button} from 'bits-ui';
 import Modal from './ui/Modal.svelte';
 import Input from './ui/Input.svelte';
 import {t} from '../lib/i18n';
 import {editEnterpriseFolder,enterpriseAdministration,enterpriseFileAction,replaceEnterpriseFile,handoverError,
   type EnterpriseFolder,type EnterpriseFile} from '../lib/enterprise-connection';

 export let inlineTitle='';
 export let mode:'permissions'|'rename'|'delete-folder'|'removed'|'replace'|'delete-file';
 export let folder:EnterpriseFolder|undefined=undefined;
 export let file:EnterpriseFile|undefined=undefined;
 export let onClose:()=>void;
 export let onChanged:(path?:string)=>Promise<void>;

 type Grant={member_id:string|null;level:number};
 const labels={permissions:'目录授权',rename:'重命名文件夹','delete-folder':'删除文件夹',
  removed:'已移除文件',replace:'替换文件','delete-file':'删除原件'};
 const levels=['','只读','编辑','管理'];
 let busy=false,error='',name='',custom=false,grants:Grant[]=[],subjects:[string,string][]=[],removed:EnterpriseFile[]=[];
 let principal='',level=1,selected:File|undefined;
 const abort=new AbortController();
 let aclVersion:number|undefined,originalManagers:string[]=[];
 $:addedManagers=custom?grants.filter(g=>g.level===3&&g.member_id&&!originalManagers.includes(g.member_id)):[];
 function readAccess(id:string){
  return enterpriseAdministration<{grants:Grant[];subjects:[string,string][];acl_version:number}>(
   'folder/permissions?'+new URLSearchParams({folder_id:id}),undefined,undefined,abort.signal);
 }

 async function run(work:()=>Promise<void>){
  if(busy)return;
  busy=true;error='';
  try{await work()}
  catch(e){if(!abort.signal.aborted)error=e instanceof Error?e.message:String(e)}
  finally{busy=false}
 }
 async function load(){
  if(mode==='removed'&&folder){
   removed=await enterpriseAdministration<EnterpriseFile[]>('files?'+new URLSearchParams({folder_id:folder.id,removed:'true'}));
  }else if(mode==='permissions'&&folder){
   const access=await readAccess(folder.id);
   aclVersion=access.acl_version;
   originalManagers=access.grants.flatMap(g=>g.level===3&&g.member_id?[g.member_id]:[]);
   grants=access.grants;
   subjects=access.subjects;
   // Every active independent folder has a direct manager. Use the snapshot,
   // since the folder list may have been loaded before a mode change.
   custom=originalManagers.length>0;
  }
 }
 function close(){if(!busy)onClose()}
 function addGrant(){
  const member_id=principal||null;
  grants=[...grants.filter(grant=>grant.member_id!==member_id),{member_id,level}];
 }
 function submit(){
  return run(async()=>{
   let path:string|undefined;
   if(mode==='permissions'&&folder){
    if(!aclVersion)return;
    try{
     const current=await readAccess(folder.id);
     if(current.acl_version!==aclVersion){
      error='信息已变化，请重新打开并核对。';aclVersion=undefined;return;
     }
     await enterpriseAdministration('folder/permissions',{folder_id:folder.id,custom,grants:custom?grants:[],acl_version:aclVersion},undefined,abort.signal);
    }catch(reason){
     aclVersion=undefined;error=handoverError(reason);return;
    }
   }else if(mode==='rename'&&folder){
    path=await editEnterpriseFolder(folder,'rename',name.trim());
   }else if(mode==='delete-folder'&&folder){
    await editEnterpriseFolder(folder,'delete');
   }else if(mode==='delete-file'&&file){
    await enterpriseFileAction(file,'delete');
   }else if(mode==='replace'&&file&&selected){
    await replaceEnterpriseFile(file,selected,abort.signal);
   }
   if(!abort.signal.aborted){onClose();await onChanged(path)}
  });
 }
 onMount(()=>{
  name=folder?.name??'';
  void run(load);
  return ()=>abort.abort();
 });
</script>

{#snippet editor()}
 <form onsubmit={event=>{event.preventDefault();void submit()}}>
  {#if inlineTitle}
   <div class="setting-row"><strong>{inlineTitle}</strong></div>
  {:else}
   <div class="dialog-head"><h2>{$t(labels[mode])}</h2></div>
  {/if}
  <div class={inlineTitle?"inline-fields tenant-file-dialog":"dialog-body tenant-file-dialog"}>
   {#if mode==='rename'}
    <label class="field-label">{$t('文件夹名称')}<Input bind:value={name} required data-autofocus disabled={busy}/></label>
   {:else if mode==='permissions'}
    <label class="field-label">{$t('授权方式')}
     <select bind:value={custom} disabled={busy||!aclVersion||!folder?.parent_id}>
      {#if folder?.parent_id}<option value={false}>{$t('继承上级目录')}</option>{/if}
      <option value={true}>{$t('独立授权')}</option>
     </select>
    </label>
    {#if custom}
     {#each grants as grant (grant.member_id)}
      <div class="access-line">
       <span>{grant.member_id?subjects.find(([id])=>id===grant.member_id)?.[1]??$t('成员'):$t('租户全员')} · {$t(levels[grant.level])}</span>
       <Button.Root type="button" class="outline" onclick={()=>grants=grants.filter(item=>item!==grant)} disabled={busy||!aclVersion}>{$t('移除')}</Button.Root>
      </div>
     {/each}
     <div class="access-line">
      <select aria-label={$t('授权对象')} disabled={busy||!aclVersion} bind:value={principal} onchange={()=>{if(!principal&&level>2)level=2}}>
       <option value="">{$t('租户全员')}</option>
       {#each subjects as [id,login] (id)}<option value={id}>{login}</option>{/each}
      </select>
      <select aria-label={$t('目录权限')} disabled={busy||!aclVersion} bind:value={level}>
       <option value={1}>{$t('只读')}</option><option value={2}>{$t('编辑')}</option>
       {#if principal}<option value={3}>{$t('管理')}</option>{/if}
      </select>
      <Button.Root type="button" class="outline" onclick={addGrant} disabled={busy||!aclVersion}>{$t('添加授权')}</Button.Root>
     </div>
    {/if}
    {#if addedManagers.length}
     <p role="status">{$t('新增管理人可读取此目录及继承权限的子目录。')}</p>
    {/if}
   {:else if mode==='removed'}
    {#each removed as item (item.id)}
     <div class="access-line"><span>{item.name}</span>
      <Button.Root type="button" class="outline" disabled={busy} onclick={()=>run(async()=>{
       await enterpriseFileAction(item,'restore');await load();await onChanged();
      })}>{$t('恢复')}</Button.Root>
     </div>
    {:else}{#if !busy}<p>{$t('没有已移除的文件')}</p>{/if}{/each}
   {:else if mode==='replace'}
    <p>{file?.name}</p>
    <input type="file" aria-label={$t('选择替换文件')} required disabled={busy} onchange={event=>selected=event.currentTarget.files?.[0]}/>
   {:else if mode==='delete-folder'}
    <p>{$t('删除「{value0}」及其中的原件？',{value0:folder?.name??''})}</p>
   {:else}
    <p>{$t('删除原件「{value0}」？',{value0:file?.name??''})}</p>
   {/if}
   {#if error}<p class="form-error" role="alert">{$t(error)}</p>{/if}
  </div>
  <div class={inlineTitle?"inline-actions":"dialog-footer"}>
   <Button.Root type="button" onclick={close} disabled={busy}>{$t(mode==='removed'?'完成':'取消')}</Button.Root>
   {#if mode!=='removed'}<Button.Root type="submit" class="primary" disabled={busy||mode==='permissions'&&!aclVersion||mode==='rename'&&!name.trim()||mode==='replace'&&!selected}>
    {$t(mode==='delete-folder'||mode==='delete-file'?'删除':mode==='replace'?'替换':'保存')}
   </Button.Root>{/if}
  </div>
 </form>
{/snippet}

{#if inlineTitle}
 <section class="settings-group" aria-label={$t(labels[mode])}>{@render editor()}</section>
{:else}
 <Modal label={$t(labels[mode])} onClose={close}>{@render editor()}</Modal>
{/if}

<style>
 .tenant-file-dialog{display:grid;gap:12px}
 .inline-fields{padding:16px;font-size:var(--text-ui)}
 .inline-fields select{max-width:100%;min-width:0}
 .inline-actions{display:flex;flex-wrap:wrap;justify-content:flex-end;gap:8px;padding:14px 16px;border-top:1px solid var(--color-rule)}
 .access-line{display:flex;align-items:center;flex-wrap:wrap;gap:8px}
 .access-line span{flex:1;overflow-wrap:anywhere}
</style>
