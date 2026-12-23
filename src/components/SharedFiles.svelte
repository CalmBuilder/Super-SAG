<script lang="ts">
 import {onMount} from 'svelte';
 import {Button} from 'bits-ui';
 import {t} from '../lib/i18n';
 import {icon} from '../lib/icons';
 import {enterpriseSharedFiles} from '../lib/enterprise-connection';
 import {sharedPath} from '../lib/domain';
 import {api} from '../lib/api';
 import type {Document} from '../lib/types';
 export let checked:string[];
 export let oncheck:(path:string)=>void;
 const roles={viewer:'只读',editor:'编辑',admin:'管理员'};
 let rows:Awaited<ReturnType<typeof enterpriseSharedFiles>>=[];
 let open=checked.some(sharedPath),busy=false,error='',preview='',body='',generation=0;
 async function load(){
  const token=++generation;
  rows=[];busy=true;error='';preview='';body='';
  try{
   const result=await enterpriseSharedFiles();
   if(token===generation)rows=result;
  }catch(e){if(token===generation)error=e instanceof Error?e.message:String(e)}
  finally{if(token===generation)busy=false}
 }
 async function read(path:string){
  const token=++generation;
  body='';error='';
  if(preview===path){preview='';return}
  preview=path;
  try{
   const doc=await api<Document>('read_document',{path});
   if(token===generation)body=doc.body;
  }catch(e){if(token===generation){preview='';error=e instanceof Error?e.message:String(e)}}
 }
 onMount(()=>{if(open)void load();return ()=>{generation++}});
</script>

<div class="shared-files">
 <Button.Root type="button" class="scope-all" aria-expanded={open} onclick={()=>{open=!open;if(open)void load()}}>
  {@html icon('network')}<span>{$t('公司共享')}</span>{@html icon(open?'down':'chevron')}
 </Button.Root>
 {#if open}
  <p>{$t('共享文件仅供只读，须单独勾选。问答和深入搜索还需来源部门许可。')}</p>
  {#if error}<p class="form-error" role="alert">{$t(error)}</p>{/if}
  {#if busy}<p role="status">{$t('正在连接…')}</p>
  {:else if !rows.length&&!error}<p>{$t('暂无可读取的共享文件。')}</p>
  {:else}
   {#each rows as row (row.file_id)}
    <div class="shared-row">
     <label>
      <input type="checkbox" checked={checked.includes(row.path)} onchange={()=>oncheck(row.path)}/>
      <span>{row.name}<small>{row.source_name} / {row.folder_name}</small>
       {#each row.organizations as org}<small>{org.name} · {$t('本部门角色')} · {$t(roles[org.role])}</small>{/each}
      </span>
     </label>
     <Button.Root type="button" class="outline small" aria-expanded={preview===row.path} onclick={()=>read(row.path)}>{$t(preview===row.path?'收起':'查看正文')}</Button.Root>
    </div>
    {#if preview===row.path}<pre role="region" aria-label={$t('共享正文')}>{body||$t('正在连接…')}</pre>{/if}
   {/each}
  {/if}
 {/if}
</div>

<style>
 .shared-files{border-top:1px solid var(--color-rule);margin-top:6px;padding-top:6px;overflow-wrap:anywhere}
 .shared-files p,.shared-files small{display:block;margin:4px 0;color:var(--color-secondary);font-size:12px;line-height:1.5}
 .shared-files .form-error{color:var(--color-danger)}
 .shared-row,.shared-row label{display:flex;gap:8px;align-items:flex-start}
 .shared-row{padding:9px 6px;align-items:center}
 .shared-row label{cursor:pointer;min-width:0;flex:1;font-size:14px}
 .shared-row input{accent-color:var(--color-accent);width:15px;height:15px;flex-shrink:0;margin:2px 0;padding:0}
 pre{white-space:pre-wrap;overflow-wrap:anywhere;overflow:auto;max-height:180px;padding:12px;margin:0;background:var(--color-panel);border-radius:var(--radius-sm);font:13px/1.6 var(--font-body)}
</style>
