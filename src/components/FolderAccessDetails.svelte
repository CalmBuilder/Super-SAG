<script lang="ts">
 import {onMount} from 'svelte';
 import {t} from '../lib/i18n';
 import {enterpriseAdministration,enterpriseMembership,type EnterpriseFolder} from '../lib/enterprise-connection';

 export let folder:EnterpriseFolder;
 type Details={acl_version:number;level:number;source_name:string;inherited:boolean;direct:number|null;tenant_all:number|null};
 type Panel={acl_version:number;subjects:[string,string][]};
 const levels=['无','只读','编辑','管理'];
 const actions=['无权访问此目录。','可查看文件。','可查看和上传文件。','可查看、上传文件和管理目录授权。'];
 const self=enterpriseMembership()?.member_id;
 let panel:Panel|undefined,details:Details|undefined,error='',member='';
 let request:AbortController|undefined;
 async function read(id:string){
  request?.abort();
  const controller=request=new AbortController();
  const {signal}=controller;
  member=id;details=undefined;error='';
  try{
   const query=new URLSearchParams({folder_id:folder.id});
   if(id)query.set('member_id',id);
   const [result,subjects]=await Promise.all([
    enterpriseAdministration<Details>('folder/access?'+query,undefined,undefined,signal),
    folder.level===3&&!panel?enterpriseAdministration<Panel>('folder/permissions?'+query,undefined,undefined,signal):panel,
   ]);
   if(signal.aborted)return;
   if(subjects&&subjects.acl_version!==result.acl_version){
    panel=undefined;error='信息已变化，请重新打开并核对。';return;
   }
   panel=subjects;details=result;
  }catch(reason){
   if(!signal.aborted){panel=undefined;error=reason instanceof Error?reason.message:String(reason)}
  }
 }
 onMount(()=>{void read('');return ()=>request?.abort()});
</script>

<section class="access-details" aria-label={$t('权限来源')}>
 {#if panel}
  <label>{$t('成员')}
   <select value={member} onchange={event=>read(event.currentTarget.value)}>
    <option value="">{$t('我的权限')}</option>
    {#each panel.subjects as [id,login]}
     {#if id!==self}<option value={id}>{login}</option>{/if}
    {/each}
   </select>
  </label>
 {/if}
 {#if error}<p role="alert" class="form-error">{$t(error)}</p>
 {:else if !details}<p role="status">{$t('正在连接…')}</p>
 {:else}
  <div aria-live="polite">
   <strong>{$t('生效权限')} · {$t(levels[details.level])}</strong>
   <p>{$t(actions[details.level])}</p>
   <dl>
    <dt>{$t(details.inherited?'继承自':'本目录授权')}</dt><dd>{details.source_name}</dd>
    <dt>{$t('直接授权')}</dt><dd>{$t(levels[details.direct??0])}</dd>
    <dt>{$t('租户全员')}</dt><dd>{$t(levels[details.tenant_all??0])}</dd>
   </dl>
   {#if details.direct&&details.tenant_all}<p>{$t('直接授权与全员授权同时适用时，取较高权限。')}</p>{/if}
  </div>
 {/if}
</section>

<style>
 .access-details{padding:16px 18px;border-bottom:1px solid var(--color-rule);font-size:var(--text-ui);overflow-wrap:anywhere}
 label{display:flex;align-items:center;gap:12px;margin-bottom:14px}
 select{max-width:70%;min-width:0;padding:5px 9px;border-radius:6px;border:1px solid var(--color-rule);background:var(--color-paper);color:inherit;font:inherit}
 strong{font-weight:600}
 dl{display:grid;grid-template-columns:minmax(0,auto) 1fr;gap:6px 20px;margin:12px 0}
 dt,p{color:var(--color-secondary)}
 dd{margin:0}
 p{font-size:var(--text-caption);line-height:1.6;margin:4px 0 0}
</style>
