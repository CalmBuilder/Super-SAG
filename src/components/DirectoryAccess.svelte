<script lang="ts">
 import {onMount} from 'svelte';
 import {Button} from 'bits-ui';
 import Modal from './ui/Modal.svelte';
 import Input from './ui/Input.svelte';
 import {t} from '../lib/i18n';
 import {editEnterpriseFolder,enterpriseAdministration,enterpriseFileAction,replaceEnterpriseFile,
   type EnterpriseFolder,type EnterpriseFile} from '../lib/enterprise-connection';

 export let mode:'permissions'|'rename'|'delete-folder'|'removed'|'replace'|'delete-file';
 export let folder:EnterpriseFolder|undefined=undefined;
 export let file:EnterpriseFile|undefined=undefined;
 export let onClose:()=>void;
 export let onChanged:(path?:string)=>Promise<void>;

 type Grant={member_id:string|null;level:number};
 const labels={permissions:'目录授权',rename:'重命名文件夹','delete-folder':'删除文件夹',
  removed:'已移除文件',replace:'替换文件','delete-file':'删除原件'};
 const levels=['','读取','编辑','管理'];
 let busy=false,error='',name='',custom=false,grants:Grant[]=[],subjects:[string,string][]=[],removed:EnterpriseFile[]=[];
 let principal='',level=1,selected:File|undefined;
 const abort=new AbortController();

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
   const access=await enterpriseAdministration<{grants:Grant[];subjects:[string,string][]}>('folder/permissions?'+new URLSearchParams({folder_id:folder.id}));
   grants=access.grants;
   subjects=access.subjects;
   custom=folder.custom;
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
    await enterpriseAdministration('folder/permissions',{folder_id:folder.id,custom,grants:custom?grants:[]});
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

<Modal label={$t(labels[mode])} onClose={close}>
 <form onsubmit={event=>{event.preventDefault();void submit()}}>
  <div class="dialog-head"><h2>{$t(labels[mode])}</h2></div>
  <div class="dialog-body tenant-file-dialog">
   {#if mode==='rename'}
    <label class="field-label">{$t('文件夹名称')}<Input bind:value={name} required data-autofocus disabled={busy}/></label>
   {:else if mode==='permissions'}
    <label class="field-label">{$t('授权方式')}
     <select bind:value={custom} disabled={busy||!folder?.parent_id}>
      {#if folder?.parent_id}<option value={false}>{$t('继承上级目录')}</option>{/if}
      <option value={true}>{$t('独立授权')}</option>
     </select>
    </label>
    {#if custom}
     {#each grants as grant (grant.member_id)}
      <div class="access-line">
       <span>{grant.member_id?subjects.find(([id])=>id===grant.member_id)?.[1]??$t('成员'):$t('租户全员')} · {$t(levels[grant.level])}</span>
       <Button.Root type="button" class="outline" onclick={()=>grants=grants.filter(item=>item!==grant)} disabled={busy}>{$t('移除')}</Button.Root>
      </div>
     {/each}
     <div class="access-line">
      <select aria-label={$t('授权对象')} bind:value={principal} onchange={()=>{if(!principal&&level>2)level=2}}>
       <option value="">{$t('租户全员')}</option>
       {#each subjects as [id,login] (id)}<option value={id}>{login}</option>{/each}
      </select>
      <select aria-label={$t('目录权限')} bind:value={level}>
       <option value={1}>{$t('读取')}</option><option value={2}>{$t('编辑')}</option>
       {#if principal}<option value={3}>{$t('管理')}</option>{/if}
      </select>
      <Button.Root type="button" class="outline" onclick={addGrant} disabled={busy}>{$t('添加授权')}</Button.Root>
     </div>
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
  <div class="dialog-footer">
   <Button.Root type="button" onclick={close} disabled={busy}>{$t(mode==='removed'?'完成':'取消')}</Button.Root>
   {#if mode!=='removed'}<Button.Root type="submit" class="primary" disabled={busy||mode==='rename'&&!name.trim()||mode==='replace'&&!selected}>
    {$t(mode==='delete-folder'||mode==='delete-file'?'删除':mode==='replace'?'替换':'保存')}
   </Button.Root>{/if}
  </div>
 </form>
</Modal>

<style>
 .tenant-file-dialog{display:grid;gap:12px}
 .access-line{display:flex;align-items:center;flex-wrap:wrap;gap:8px}
 .access-line span{flex:1;overflow-wrap:anywhere}
</style>
