<script lang="ts">
 import {onMount} from 'svelte';
 import {Button} from 'bits-ui';
 import {t} from '../lib/i18n';
 import {auditDownload,EnterpriseError,enterpriseRequest,type EnterpriseSession} from '../lib/enterprise-connection';
 import Modal from './ui/Modal.svelte';

 export let session:EnterpriseSession;
 export let platform:boolean;
 export let onClose:()=>void;
 type Page={items:Record<string,string|number|null>[];snapshot_id:string;snapshot_max_id:number;next_cursor:number};
 const lifetime=new AbortController();
 let page:Page|undefined,busy=false,error='',filter='',params:Record<string,string>={};
 const fields=[...(platform?['tenant_id']:[]),'action','result','actor_type','actor_id','from','to'];
 const titles:Record<string,string>={tenant_id:'租户 ID',action:'审计动作',result:'审计结果',actor_type:'主体类型',actor_id:'主体 ID',from:'起始时间（含）',to:'结束时间（不含）'};
 function filters(){
  const q=new URLSearchParams();
  for(const key of fields){
   const value=params[key]?.trim();
   if(value)q.set(key,['from','to'].includes(key)?String(new Date(value).getTime()/1000):value);
  }
  return q.toString();
 }
 async function run(mode:'first'|'next'|'csv'){
  if(busy)return;
  busy=true;error='';
  try{
   if(mode==='first'){page=undefined;filter=filters()}
   const q=new URLSearchParams(filter);
   if(page){
    q.set('snapshot_id',page.snapshot_id);
    q.set('snapshot_max_id',String(page.snapshot_max_id));
    if(mode==='next')q.set('after_id',String(page.next_cursor));
    if(mode==='csv')q.set('format','csv');
   }
   const path=(platform?'platform/':'')+'audit?'+q.toString();
   if(mode!=='csv'){page=await enterpriseRequest<Page>(path,undefined,session,lifetime.signal);return}
   const blob=await auditDownload(path,session,lifetime.signal);
   if(lifetime.signal.aborted)return;
   const link=document.createElement('a');
   link.href=URL.createObjectURL(blob);
   link.download=platform?'platform-audit.csv':'tenant-audit.csv';
   link.click();
   setTimeout(()=>URL.revokeObjectURL(link.href),1000);
  }catch(e){
   page=undefined;
   error=e instanceof EnterpriseError?e.message:'审计结果不完整，请重新查询。';
  }finally{busy=false}
 }
 onMount(()=>{void run('first');return ()=>lifetime.abort()});
</script>
<Modal label={$t(platform?'平台审计':'租户审计')} {onClose} class="audit-dialog">
 <div class="dialog-head"><h2>{$t(platform?'平台审计':'租户审计')}</h2></div>
 <div class="dialog-body audit">
  <form onsubmit={e=>{e.preventDefault();void run('first')}}>
   {#each fields as key}
    <label>{$t(titles[key])}
     {#if key==='result'||key==='actor_type'}
      <select disabled={busy} bind:value={params[key]} onchange={()=>page=undefined}>
       <option value="">—</option>
       {#each key==='result'?['ok','failed','denied']:['user','member','deployment','api_key','application','unknown'] as item}<option>{item}</option>{/each}
      </select>
     {:else}
      <input disabled={busy} type={key==='from'||key==='to'?'datetime-local':'text'} value={params[key]??''} oninput={e=>{params[key]=e.currentTarget.value;page=undefined}}/>
     {/if}
    </label>
   {/each}
   <Button.Root type="submit" class="primary" disabled={busy}>{$t('查询审计')}</Button.Root>
  </form>
  {#if error}<p class="form-error" role="alert">{$t(error)}</p>{/if}
  {#if page?.items.length}
   <div class="results"><table>
    <thead><tr>{#each Object.keys(page.items[0]) as name}<th>{name}</th>{/each}</tr></thead>
    <tbody>{#each page.items as row}<tr>
     {#each Object.entries(row) as [key,value]}<td>{key==='created_at'?new Date(Number(value)*1000).toLocaleString():value??'—'}</td>{/each}
    </tr>{/each}</tbody>
   </table></div>
  {:else if page}<p>{$t('无匹配事件')}</p>{/if}
 </div>
 <div class="dialog-footer">
  <Button.Root type="button" class="outline" disabled={busy||!page?.next_cursor} onclick={()=>run('next')}>{$t('下一页')}</Button.Root>
  <Button.Root type="button" class="outline" disabled={busy||!page} onclick={()=>run('csv')}>{$t('导出全部 CSV')}</Button.Root>
  <Button.Root type="button" onclick={onClose}>{$t('关闭')}</Button.Root>
 </div>
</Modal>
<style>
 :global(.audit-dialog){width:min(95vw,1080px);max-width:95vw}
 .audit{display:grid;gap:12px;grid-template-columns:minmax(0,1fr)}
 form{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(200px,100%),1fr));gap:8px;align-items:end}
 label{display:grid;gap:4px;font-size:13px}
 input,select{min-width:0;width:100%;padding:6px;height:34px}
 .results{overflow:auto;max-height:45vh}
 table{border-collapse:collapse;font-size:12px;white-space:nowrap}
 th,td{padding:6px 10px;text-align:left;border-bottom:1px solid var(--color-rule)}
 th{position:sticky;top:0;background:var(--color-paper)}
</style>
