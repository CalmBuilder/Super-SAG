<script lang="ts">
 import {onMount} from 'svelte';
 import {Button} from 'bits-ui';
 import {t} from '../lib/i18n';
 import {icon} from '../lib/icons';
 import {requestId} from '../lib/web-connection';
 import {enterpriseAdministration as api,enterpriseMembership,EnterpriseError,notifyEnterpriseSessionChanged,type EnterpriseFolder} from '../lib/enterprise-connection';
 import Input from './ui/Input.svelte';
 import Select from './ui/Select.svelte';

 export let onBack:()=>void;
 type Org={id:string;name:string;role:string;version:number};
 type Destination={url:string;model:string;proxy:string};
 type Share={share_id:string;source_tenant_id:string;folder_id?:string;folder_ids?:string[];version:number;state:'active'|'pending';models?:Destination[]};
 type Versions={organization_version:number;acl_version:number};
 type Preview=Versions & {folder_id:string;organization_id:string;folder_ids:string[];can_confirm:boolean;recipients?:{tenant_id:string;name:string}[]};
 type List=Versions & {shares:Share[]};
 const member=enterpriseMembership()!;
 const lifetime=new AbortController();
 let organizations:Org[]=[],organization='',folders:EnterpriseFolder[]=[],folder='';
 let departments=new Map<string,string>(),list:List|undefined,preview:Preview|undefined,withdrawing:Share|undefined;
 let models:Destination[]=[],busy=false,error='',notice='';
 $:org=organizations.find(o=>o.id===organization);
 $:available=folders.filter(f=>f.level===3);
 $:record=list?.shares.find(s=>s.folder_id===folder&&s.source_tenant_id===member.tenant_id);
 $:scope=[...(record?.folder_ids??preview?.folder_ids??[])].sort((a,b)=>location(a).localeCompare(location(b)));
 function location(id:string){
  const names=[];
  for(let f=folders.find(f=>f.id===id);f;){
   names.unshift(f.name);
   const parent=f.parent_id;
   f=folders.find(item=>item.id===parent);
  }
  return names.join(' / ');
 }
 function title(row:Share){
  return row.folder_id?location(row.folder_id):(departments.get(row.source_tenant_id)??row.source_tenant_id)+' · '+row.share_id;
 }
 function get<T>(path:string){return api<T>(path,undefined,undefined,lifetime.signal)}
 function clear(){
  folder='';models=[];preview=undefined;withdrawing=undefined;
 }
 async function run(work:()=>Promise<void>){
  if(busy)return;
  busy=true;error='';notice='';
  try{await work()}
  catch(reason){
   if(lifetime.signal.aborted)return;
   clear();list=undefined;folders=[];departments=new Map();organizations=[];
   error=reason instanceof EnterpriseError?(reason.status===409?'信息已变化，请重新打开并核对。':reason.message):'操作结果未确认，请刷新并核对共享记录。';
  }finally{busy=false}
 }
 async function load(id=organization){
  clear();list=undefined;
  organizations=await get<Org[]>('organizations');
  const current=organizations.find(o=>o.id===id)??organizations[0];
  organization=current?.id??'';
  if(!current)return;
  const [dirs,records,people]=await Promise.all([
   get<EnterpriseFolder[]>('folders'),
   get<List>('folder/shares?organization_id='+organization),
   member.role==='member'?undefined:get<{version:number;members:{tenant_id:string;name:string}[]}>('organizations/'+organization+'/members')
  ]);
  if(current.version!==records.organization_version||people&&people.version!==records.organization_version)
   throw new EnterpriseError(409,'');
  folders=dirs;list=records;
  departments=new Map(people?.members.map(m=>[m.tenant_id,m.name]));
 }
 async function select(id:string){
  clear();
  const data=await get<Preview>('folder/share-preview?'+new URLSearchParams({folder_id:id,organization_id:organization}));
  if(!list||data.acl_version!==list.acl_version||data.organization_version!==list.organization_version)
   throw new EnterpriseError(409,'');
  folder=id;preview=data;
 }
 function submit(action:'apply'|'confirm'|'revoke'){
  const item=action==='revoke'?withdrawing:record;
  const v=action==='revoke'?list:preview;
  if(!v||busy||action!=='apply'&&!item)return;
  if(action==='confirm'&&(!preview?.can_confirm||!preview.recipients))return;
  const targets=models.map(m=>({url:m.url.trim(),model:m.model.trim(),proxy:m.proxy.trim()}));
  if(action==='confirm'&&targets.some(m=>!valid(m))){
   error='请填写模型名和完整接口地址。地址与代理不得包含凭据、查询参数或片段。';return;
  }
  const id=folder;
  const body={operation_id:requestId(),action,acl_version:v.acl_version,organization_version:v.organization_version,
   ...(action==='apply'?{folder_id:id,organization_id:organization}:{share_id:item!.share_id,version:item!.version}),
   ...(action==='confirm'?{folder_ids:preview!.folder_ids,recipient_ids:preview!.recipients!.map(r=>r.tenant_id),models:targets}:{})};
  return run(async()=>{
   await api('folder/shares',body,undefined,lifetime.signal);
   notifyEnterpriseSessionChanged();
   await load();
   if(action!=='revoke'&&list?.shares.some(s=>s.folder_id===id))await select(id);
   notice=action==='apply'?'申请已提交，确认前其他部门无法读取。':action==='confirm'?'已发布只读共享。':'已撤回共享。';
  });
 }
 function valid(m:Destination){
  try{
   const u=new URL(m.url);
   if(!m.model||m.url!==u.href||u.username||u.password||/[?#]/.test(m.url)||
    !(u.protocol==='https:'||u.protocol==='http:'&&['localhost','127.0.0.1','[::1]'].includes(u.hostname)))return false;
   if(m.proxy==='direct')return true;
   const p=new URL(m.proxy);
   return !!p.hostname&&['http:','https:','socks5:','socks5h:'].includes(p.protocol)&&!p.username&&!p.password&&!/[?#]/.test(m.proxy)&&!m.proxy.endsWith('/')&&(!p.pathname||p.pathname==='/');
  }catch{return false}
 }
 onMount(()=>{void run(()=>load());return ()=>lifetime.abort()});
</script>

<section class="settings-group sharing" aria-label={$t('公司共享')}>
 <div class="setting-row">
  <Button.Root class="outline" disabled={busy} onclick={onBack}>{@html icon('back')}{$t('返回目录授权')}</Button.Root>
  <Button.Root class="outline" disabled={busy} onclick={()=>run(()=>load())}>{@html icon('refresh')}{$t('刷新')}</Button.Root>
 </div>
 {#if error}<p role="alert" class="form-error">{$t(error)}</p>{/if}
 {#if notice}<p role="status">{$t(notice)}</p>{/if}
 {#if !busy&&!error&&!org}<p>{$t('当前部门尚未加入组织。')}</p>{/if}
 {#if org&&list}
  <div class="setting-row">
   <div><strong>{$t('公司共享')}</strong><p>{$t('仅共享所选目录和继承授权的子目录。独立授权的子目录及其下级不共享。')}</p></div>
   <Select label={$t('组织')} items={organizations.map(o=>({value:o.id,label:o.name}))} value={organization} disabled={busy} onValueChange={id=>run(()=>load(id))}/>
  </div>
  {#if org.role!=='viewer'&&available.length}
   <div class="setting-row">
    <strong>{$t('共享目录')}</strong>
    <Select label={$t('共享目录')} placeholder={$t('选择目录')} items={available.map(f=>({value:f.id,label:location(f.id)}))} value={folder} disabled={busy} onValueChange={id=>run(()=>select(id))}/>
   </div>
  {/if}
  {#if preview}
   <div class="details">
    <strong>{$t('只读范围')} · {scope.length}</strong>
    <ul>{#each scope as id}<li>{location(id)}</li>{/each}</ul>
    <p>{$t('新建的继承子目录会自动共享。接收方可查阅和搜索正文，不能下载原件、编辑、查看笔记或再次共享。')}</p>
    {#if preview.recipients}
     <strong>{$t('当前接收部门')}</strong>
     <ul>{#each preview.recipients as dept}<li>{dept.name}</li>{:else}<li>{$t('暂无接收部门')}</li>{/each}</ul>
    {/if}
    <p>{$t('以后加入该组织的部门也可能读取这些资料。请勿发布仅限指定成员查看的资料。')}</p>
    <strong>{$t('模型许可')}</strong>
    {#if record?.state==='active'}
     {#if record.models}
      {#each record.models as target}<p>{target.model} · {target.url} · {target.proxy}</p>
      {:else}<p>{$t('未授权向模型发送共享资料。')}</p>{/each}
     {:else}<p>{$t('模型许可仅确认人可见。')}</p>{/if}
    {:else}
     <p>{$t('默认不向模型发送共享资料。问答和深入搜索须分别核准完整接口地址、模型名及代理。')}</p>
     {#if record&&preview.can_confirm}
      {#each models as target,i}
       <fieldset disabled={busy}>
        <label>{$t('完整接口地址')}<Input type="url" bind:value={target.url} autocomplete="off" maxlength={2048} placeholder="https://…/v1/chat/completions"/></label>
        <label>{$t('模型名')}<Input bind:value={target.model} maxlength={256} autocomplete="off"/></label>
        <label>{$t('代理（直连填 direct）')}<Input bind:value={target.proxy} maxlength={512} autocomplete="off"/></label>
        <Button.Root class="outline" onclick={()=>models=models.filter((_,n)=>n!==i)}>{$t('移除')}</Button.Root>
       </fieldset>
      {/each}
      <Button.Root class="outline" disabled={busy||models.length>=32} onclick={()=>models=[...models,{url:'',model:'',proxy:'direct'}]}>{@html icon('plus')}{$t('添加模型许可')}</Button.Root>
      {#if models.length}<p>{$t('只填写服务地址，切勿填写密钥或密码。')}</p>{/if}

      <div class="actions"><Button.Root class="primary" disabled={busy} onclick={()=>submit('confirm')}>{$t('确认发布共享')}</Button.Root></div>
     {:else if !record}
      <div class="actions"><Button.Root class="primary" disabled={busy} onclick={()=>submit('apply')}>{$t('申请共享')}</Button.Root></div>
     {:else}<p>{$t('等待同时有目录管理权的部门所有者或管理员确认。')}</p>{/if}
    {/if}
   </div>
  {/if}
  <h3>{$t('共享记录')}</h3>
  {#each list.shares as row (row.share_id)}
   <div class="setting-row">
    <div><strong>{title(row)}</strong><p>{$t(row.state==='active'?'已共享':'待确认共享')}</p></div>
    {#if withdrawing===row}
     <p>{$t('撤回后如需再次共享，须重新申请并确认。')}</p>
     <div class="actions">
      <Button.Root class="outline" disabled={busy} onclick={()=>withdrawing=undefined}>{$t('取消')}</Button.Root>
      <Button.Root class="danger" disabled={busy} onclick={()=>submit('revoke')}>{$t('确认撤回')}</Button.Root>
     </div>
    {:else}
     <div class="actions">
      {#if row.folder_id}<Button.Root class="outline" disabled={busy} onclick={()=>run(()=>select(row.folder_id!))}>{$t('核对范围')}</Button.Root>{/if}
      <Button.Root class="outline" disabled={busy} onclick={()=>{clear();notice='';withdrawing=row}}>{$t('撤回共享')}</Button.Root>
     </div>
    {/if}
   </div>
  {:else}<p>{$t('暂无共享记录。')}</p>{/each}
 {/if}
</section>

<style>
 .sharing{overflow-wrap:anywhere}
 .sharing .setting-row,.actions{display:flex;gap:8px;flex-wrap:wrap;align-items:center}
 .sharing :global(.ui-select){max-width:100%;min-width:0}
 .sharing p,.sharing li{font-size:13px;color:var(--color-secondary);line-height:1.55;margin:0}
 .sharing h3{font-size:14px;margin:20px 16px 8px}
 .details{display:grid;gap:10px;padding:16px;background:var(--color-panel);border:1px solid var(--color-rule);border-radius:var(--radius-md);grid-template-columns:minmax(0,1fr)}
 .details ul{padding-left:20px;margin:0;max-height:144px;overflow:auto}
 .details :global(button){justify-self:start}
 .actions{justify-content:flex-end}
 fieldset{display:grid;grid-template-columns:minmax(0,1fr) minmax(0,1fr) auto;align-items:end;gap:10px;min-width:0;padding:0;border:0;margin:0}
 fieldset label{display:grid;min-width:0;gap:5px;font-size:13px}
 fieldset label:first-child{grid-column:1/-1}
 fieldset :global(input){min-width:0;width:100%;font-family:var(--font-mono);font-size:13px}
 @media(max-width:680px){fieldset{grid-template-columns:minmax(0,1fr)}}
</style>
