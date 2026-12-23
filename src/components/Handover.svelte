<script lang="ts">
 import {onMount} from 'svelte';
 import {Button} from 'bits-ui';
 import {t} from '../lib/i18n';
 import {enterpriseAdministration, enterpriseRequest, type Membership} from '../lib/enterprise-connection';

 export let target:{user_id:string}|{member_id:string};
 export let mine=false;
 export let onMember:((value:{acl_version:number;state:string;role:string})=>void)|undefined=undefined;
 export let onAccount:((value:{session_version:number;enabled:boolean})=>void)|undefined=undefined;
 type Impact={
  member_id:string;role:Membership['role'];managed_count:number;sole_count:number;
  pending_sole_count:number;active_jobs:number;live_keys:number;
 };
 type Department=Impact&{name:string;member_state:Membership['state'];state:string};
 type Member=Impact&{
  acl_version:number;state:Membership['state'];enabled:boolean;
  folders:{folder_id:string;name:string;sole_manager:boolean}[];
 };
 const roles={owner:'所有者',admin:'管理员',member:'成员'};
 const abort=new AbortController();
 let rows:(Department|Member)[]=[];
 let busy=true,error='',accountFrozen=false;
 async function load(){
  busy=true;rows=[];error='';
  const {signal}=abort;
  try{
   if('user_id' in target){
    const response=await enterpriseRequest<{departments:Department[];session_version:number;enabled:boolean}>(
     'platform/user/handover?'+new URLSearchParams(target),undefined,undefined,signal);
    if(signal.aborted)return;
    accountFrozen=!response.enabled;
    rows=response.departments;
    onAccount?.(response);
   }else{
    const member=await enterpriseAdministration<Member>(
     'member/handover?'+new URLSearchParams(target),undefined,undefined,signal);
    if(signal.aborted)return;
    rows=[member];
    onMember?.(member);
   }
  }catch(reason){
   if(!signal.aborted)error=reason instanceof Error?reason.message:String(reason);
  }finally{
   if(!signal.aborted)busy=false;
  }
 }
 onMount(()=>{void load();return()=>abort.abort()});
</script>

<section class="handover" aria-label={$t('交接清单')} aria-busy={busy}>
 <div class="heading">
  <strong>{$t(mine?'我的交接清单':'交接清单')}</strong>
  {#if !onMember&&!onAccount}
   <Button.Root type="button" class="outline" disabled={busy} onclick={load}>{$t('刷新')}</Button.Root>
  {/if}
 </div>
 {#if busy}<p role="status">{$t('正在读取…')}</p>
 {:else if error}<p class="form-error" role="alert">{$t(error)}</p>
 {:else if !rows.length}<p>{$t('没有待处理的部门身份。')}</p>
 {:else}
  {#each rows as row (row.member_id)}
   {@const invited=('member_state' in row?row.member_state:row.state)==='invited'}
   <div class="entry">
    <div class="summary">
     {#if 'name' in row}<strong>{row.name}</strong>{/if}
     <span>{$t(invited?'待确认':roles[row.role])}</span>
     {#if 'name' in row&&accountFrozen}<span>{$t('仍有部门身份')}</span>{/if}
     {#if row.state==='paused'}<span>{$t('已暂停')}</span>{/if}
     {#if 'enabled' in row&&!row.enabled}<span>{$t('已冻结')}</span>{/if}
    </div>
    {#if !invited}
     {#if row.role==='owner'}<p class="attention">{$t('移除前须先交接部门所有权。')}</p>{/if}
     <dl>
      <div><dt>{$t('直接管理的目录')}</dt><dd>{row.managed_count}</dd></div>
      <div><dt>{$t('仅此人管理')}</dt><dd>{row.sole_count}</dd></div>
      <div><dt>{$t('已启用的任务')}</dt><dd>{row.active_jobs}</dd></div>
      <div><dt>{$t('有效 Key')}</dt><dd>{row.live_keys}</dd></div>
     </dl>
     {#if row.pending_sole_count}
      <p class="attention">{$t('其中 {value0} 个独管目录尚未建成，请等待创建完成或联系部署者检查。',{value0:row.pending_sole_count})}</p>
     {/if}
     {#if 'folders' in row&&row.managed_count}
      {#if row.folders.length<row.managed_count}
       <p>{$t('有 {value0} 个目录只计入数量。仅列出你有管理权的已建目录。',{value0:row.managed_count-row.folders.length})}</p>
      {/if}
      {#if row.folders.length}
       <ul>
        {#each row.folders as folder (folder.folder_id)}
         <li><span>{folder.name}</span><span>{$t(folder.sole_manager?'仅此人管理':'另有管理人')}</span></li>
        {/each}
       </ul>
      {/if}
     {/if}
    {/if}
   </div>
  {/each}
 {/if}
</section>

<style>
 .handover{background:var(--color-panel);padding:12px 16px;font:var(--text-body)/1.55 var(--font-body);overflow-wrap:anywhere}
 .heading,.summary,li{display:flex;align-items:center;gap:6px 12px;flex-wrap:wrap}
 .heading,li{justify-content:space-between}
 .entry{padding:10px 0 4px}
 .entry+.entry,ul{border-top:1px solid var(--color-rule);margin-top:8px}
 dl{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(140px,100%),1fr));gap:8px 20px;margin:8px 0 0}
 dl div{display:flex;align-items:baseline;gap:8px}
 dt,p,.summary span,li span+span{color:var(--color-secondary)}
 dd{margin:0;font-weight:600;font-variant-numeric:tabular-nums}
 p{margin:6px 0 0}
 .attention,.form-error{color:var(--color-danger)}
 ul{list-style:none;padding:6px 0 0}
 li{padding:4px 0}
</style>
