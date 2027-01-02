<script lang="ts">
 import {onMount} from 'svelte';
 import {Button} from 'bits-ui';
 import {language} from '../lib/i18n';
 import {enterpriseRequest} from '../lib/enterprise-connection';

 type Row={
  tenant_id:string; name:string; active_requests:number; limit:number; effective_limit:number; version:number;
  history:{peak:number;peak_at:number;reached:number;reached_at:number;reached_limit:number;denied:number;denied_at:number;reason:string}
 };
 type Report={active_requests:number;global_limit:number;default_limit:number;tenants:Row[]};
 const endpoint='platform/concurrency';
 let report:Report|undefined,editing:Row|undefined;
 let draft='',error='',saved='',query='',saving=false,updated='';
 let pending:AbortController|undefined,disposed=false;
 $:en=$language==='en';
 $:valid=!!report&&/^[0-9]+$/.test(draft)&&Number(draft)<=report.default_limit;
 $:rows=report?.tenants.filter(r=>[r.name,r.tenant_id].some(s=>s.toLowerCase().includes(query.toLowerCase().trim())))??[];
 function time(seconds:number,english:boolean){
  return seconds?new Date(seconds*1000).toLocaleString(english?'en-GB':'zh-CN',{hour12:false}):'—';
 }
 async function refresh(){
  if(pending||saving||disposed)return;
  const controller=pending=new AbortController();
  try{
   const next=await enterpriseRequest<Report>(endpoint,undefined,undefined,controller.signal);
   if(controller.signal.aborted)return;
   report=next;
   updated=new Date().toLocaleTimeString(en?'en-GB':'zh-CN',{hour12:false});
   if(!editing)error='';
  }catch(e){
   if(controller.signal.aborted)return;
   report=undefined;editing=undefined;saved='';
   error=e instanceof Error?e.message:String(e);
  }finally{if(pending===controller)pending=undefined}
 }
 function edit(row?:Row){
  editing=row;draft=String(row?.limit??0);error='';saved='';
 }
 async function save(row:Row){
  if(!valid||saving||!editing||row.version!==editing.version)return;
  pending?.abort();pending=undefined;saving=true;error='';
  try{
   await enterpriseRequest(endpoint,{tenant_id:row.tenant_id,version:editing.version,limit:Number(draft)});
   editing=undefined;
   saved=row.tenant_id;
  }catch(e){error=e instanceof Error?e.message:String(e)}
  finally{saving=false;await refresh()}
 }
 onMount(()=>{
  void refresh();
  const timer=setInterval(()=>{if(!document.hidden)void refresh()},3000);
  return()=>{disposed=true;clearInterval(timer);pending?.abort()};
 });
</script>

<div class="concurrency">
 {#if report}
  <div class="summary">
   <div>
    <strong>{en?'Concurrent requests across all departments':'全部门当前并发请求数'}</strong>
    <div class="count">{report.active_requests} <span>/ {report.global_limit}</span></div>
   </div>
   <div class="stamp">
    <span>{en?'Updated':'更新于'} {updated} · {en?'Every 3s':'每 3 秒刷新'}</span>
    <Button.Root type="button" class="outline" disabled={saving} onclick={refresh}>{en?'Refresh':'立即刷新'}</Button.Root>
   </div>
  </div>
  <p>{en?'Counts requests still in progress, including open event streams. Per-minute application limits are separate.':'统计尚未结束的受控请求，包含网页实时事件流。应用每分钟请求数单独计算。'}</p>
  <div class="tools">
   <strong>{en?'Departments':'部门列表'} · {rows.length}</strong>
   <input type="search" aria-label={en?'Find a department':'查找部门'} placeholder={en?'Department name or ID':'搜索部门名称或 ID'} bind:value={query} disabled={!!editing}/>
  </div>
  <div class="settings-group">
   {#each rows as row (row.tenant_id)}
    {@const h=row.history}
    {@const full=row.active_requests>=row.effective_limit}
    <section class:full aria-label={row.name}>
     <div class="top">
      <div>
       <h3>{row.name}</h3>
       <small>{row.tenant_id}</small>
      </div>
      <Button.Root class="outline" type="button" disabled={!!editing} onclick={()=>edit(row)}>{en?'Set limit':'设置上限'}</Button.Root>
     </div>
     <div class="stats">
      <div>
       <span>{en?'Current / limit':'当前并发 / 生效上限'}</span>
       <b>{row.active_requests} / {row.effective_limit}</b>
       <small>{full?(en?'At capacity':'已达上限'):row.limit===0?(en?'Default':'使用默认值'):(en?'Configured ':'手动设置 ')+row.limit}</small>
      </div>
      <div><span>{en?'All-time peak':'历史并发峰值'}</span><b>{h.peak}</b><small>{time(h.peak_at,en)}</small></div>
      <div><span>{en?'Limit reached':'达到部门上限次数'}</span><b>{h.reached}</b><small>{time(h.reached_at,en)}</small></div>
      <div><span>{en?'Requests rejected':'并发拒绝次数'}</span><b>{h.denied}</b><small>{time(h.denied_at,en)}</small></div>
     </div>
     <div class="track" aria-hidden="true"><i style:width={Math.min(100,100*row.active_requests/row.effective_limit)+'%'}></i></div>
     {#if h.denied}
      <p>{en?'Last rejection due to ':'最近拒绝原因 · '}{h.reason==='global'?(en?'service limit':'服务并发上限'):(en?'department limit':'部门并发上限')}</p>
     {/if}
     {#if editing?.tenant_id===row.tenant_id}
      <form onsubmit={e=>{e.preventDefault();void save(row)}}>
       <label>{en?'Maximum concurrent requests':'部门并发请求上限'}
        <input type="text" inputmode="numeric" maxlength="5" bind:value={draft} disabled={saving} aria-invalid={!valid}/>
       </label>
       <p>{en?'Enter 0 to use the default':'填 0 恢复默认值'} {report.default_limit}{en?'. Existing requests continue. Changes apply to new requests immediately.':'。保存后立即生效，正在处理的请求会继续执行。'}</p>
       {#if !valid}<p class="form-error">{en?'Enter a whole number from 0 to ':'请输入 0 到 '}{report.default_limit}{en?'':' 之间的整数'}</p>
       {:else if editing.version!==row.version}<p class="form-error">{en?'Another administrator changed this limit. Cancel and reopen to review it.':'其他管理员已修改上限，请取消后重新设置。'}</p>
       {:else if Number(draft)>0&&Number(draft)<=row.active_requests}
        <p>{en?'New requests will receive 429 until usage drops below this limit.':'当前并发数已达到或超过这个值。并发数降到上限以下前，新受控请求将收到 429。'}</p>
       {/if}
       {#if error}<p class="form-error" role="alert">{error}</p>{/if}
       <div class="buttons">
        <Button.Root type="button" class="outline" disabled={saving} onclick={()=>edit()}>{en?'Cancel':'取消'}</Button.Root>
        <Button.Root type="submit" class="primary" disabled={saving||!valid||editing.version!==row.version}>{en?'Save limit':'保存上限'}</Button.Root>
       </div>
      </form>
     {/if}
     {#if saved===row.tenant_id&&!editing}<p role="status">{en?'Limit saved':'并发上限已保存'}</p>{/if}
    </section>
   {:else}<p class="empty">{en?'No matching departments':'没有匹配的部门'}</p>{/each}
  </div>
  <p>{en?'Times show when the peak was first recorded and when the latest limit or rejection occurred. Filter platform audit by concurrency_reached, concurrency_denied or concurrency_limit_changed.':'时间分别表示首次达到历史峰值、最近达到部门上限和最近并发拒绝。平台审计可按 concurrency_reached、concurrency_denied、concurrency_limit_changed 查询。'}</p>
 {:else if error}<p class="form-error" role="alert">{error}</p>
 {:else}<p role="status">{en?'Loading…':'正在读取并发数据…'}</p>{/if}
</div>

<style>
 .concurrency{font-size:var(--text-ui);font-variant-numeric:tabular-nums;overflow-wrap:anywhere}
 .summary,.top,.tools,.stamp,label,.buttons{display:flex;align-items:center;justify-content:space-between;gap:10px;flex-wrap:wrap}
 .summary{border-left:3px solid var(--color-focus);padding-left:14px}
 .count{font-size:26px;line-height:1.4;font-weight:600}
 .count span{font-size:17px}
 p,small,.stamp,.stats span,.count span{color:var(--color-secondary)}
 p{margin:10px 0;line-height:1.6}
 .tools{margin:24px 0 10px}
 input{padding:7px 10px;min-width:0;max-width:100%;border:1px solid var(--color-rule);border-radius:6px;background:var(--color-panel);color:inherit}
 input:focus-visible{outline:2px solid var(--color-focus)}
 section,.empty{padding:16px 18px}
 section+section{border-top:1px solid var(--color-rule)}
 h3{font-size:15px;font-weight:600;margin:0 0 3px}
 small,.stamp{font-size:12px}
 .stats{display:grid;grid-template-columns:repeat(4,minmax(0,1fr));gap:14px;margin:16px 0}
 .stats b{display:block;font-size:17px;font-weight:600;margin:4px 0}
 .track{height:4px;border-radius:4px;background:var(--color-rule);overflow:hidden}
 .track i{display:block;height:100%;background:var(--color-focus)}
 .full .track i{background:#cf7715}
 form{border-top:1px solid var(--color-rule);padding-top:16px;margin-top:16px}
 label{justify-content:flex-start;font-weight:600}
 label input{width:100px;font-weight:400}
 .buttons{justify-content:flex-end}
 .form-error{color:var(--color-danger,#b54132)}
 @media(max-width:960px){.stats{grid-template-columns:repeat(2,minmax(0,1fr))}}
 @media(max-width:540px){section{padding:14px}.tools input{width:100%}.stamp{width:100%}.stats{gap:12px 8px}}
</style>
