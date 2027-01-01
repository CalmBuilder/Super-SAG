<script lang="ts">
 import {tick} from 'svelte';
 import {language} from '../lib/i18n';
 import {icon} from '../lib/icons';
 import {zh,en,type HelpTopic} from '../lib/enterprise-help';

 let dialog:HTMLDialogElement,search:HTMLInputElement,headline:HTMLHeadingElement;
 let english=false,topic:HelpTopic='start',query='';
 $: guides=english?en:zh;
 $: terms=query.trim().toLowerCase().split(/\s+/);
 $: results=guides.filter(g=>{
  const body=[g.title,g.role,g.where,...g.steps.flat(),g.result,g.fix].join(' ').toLowerCase();
  return terms.every(t=>body.includes(t));
 });
 $: active=results.find(g=>g.id===topic)??results[0];

 export async function open(id:HelpTopic){
  english=$language==='en';
  query='';
  topic=id;
  await tick();
  dialog.showModal();
  search.focus();
 }
 async function select(id:HelpTopic){
  topic=id;
  await tick();
  headline?.focus();
 }
 function switchLanguage(){
  topic=active?.id??topic;
  english=!english;
  query='';
 }
</script>

<dialog class="enterprise-help" bind:this={dialog} aria-labelledby="guide-title" lang={english?'en':'zh-CN'}>
 <header>
  {@html icon('book')}<h2 id="guide-title">{english?'Help center':'帮助中心'}</h2>
  <button type="button" class="locale" onclick={switchLanguage}>{english?'中文':'English'}</button>
  <button type="button" class="icon-button" aria-label={english?'Close help':'关闭帮助'} onclick={()=>dialog.close()}>{@html icon('close')}</button>
 </header>
 <div class="layout">
  <div class="topics">
   <div class="search">
    {@html icon('search')}
    <input type="search" bind:this={search} bind:value={query} aria-label={english?'Search help':'搜索帮助'}
     placeholder={english?'Search help':'搜索帮助'} onkeydown={event=>{if(!event.isComposing&&event.key==='Enter'&&active)void select(active.id)}}/>
   </div>
   <nav aria-label={english?'Help topics':'帮助主题'}>
    {#each results as guide}
     <button type="button" aria-current={active===guide?'page':undefined} onclick={()=>select(guide.id)}>{guide.title}</button>
    {/each}
   </nav>
   {#if results.length}
    <select aria-label={english?'Help topic':'帮助主题'} value={active.id} onchange={event=>select(event.currentTarget.value as HelpTopic)}>
     {#each results as guide}
      <option value={guide.id}>{guide.title}</option>
     {/each}
    </select>
   {/if}
   <small>{english?'Available offline':'可离线查阅'}</small>
  </div>
  {#if active}
   {#key active}
    <article aria-labelledby="guide-heading">
     <h3 bind:this={headline} id="guide-heading" tabindex="-1">{active.title}</h3>
     <p class="role">{active.role}</p>
     <div class="route">{@html icon('route')}<p>{active.where}</p></div>
     <ol class:faq={active.id==='faq'}>
      {#each active.steps as [label,detail]}
       <li><h4>{label}</h4><p>{detail}</p></li>
      {/each}
     </ol>
     <div class="outcome">
      <h4>{english?'What to expect':'预期结果'}</h4><p>{active.result}</p>
      <h4>{english?'If you need help':'遇到问题'}</h4><p>{active.fix}</p>
     </div>
    </article>
   {/key}
  {:else}
   <div class="empty">
    <p role="status">{english?'No matching guide. Try “folder” or “MCP”.':'没有匹配的主题。试试“目录”或“MCP”。'}</p>
    <button type="button" class="outline" onclick={()=>{query='';search.focus()}}>{english?'Clear search':'清空搜索'}</button>
   </div>
  {/if}
 </div>
</dialog>

<style>
 .enterprise-help{margin:auto;width:min(920px,calc(100vw - 32px));height:min(735px,90dvh);max-height:94dvh;overflow:hidden;font:var(--text-ui)/1.6 var(--font-body);background:var(--color-paper);color:var(--color-ink);border:1px solid var(--color-rule);border-radius:14px;box-sizing:border-box;overflow-wrap:anywhere}
 .enterprise-help[open]{display:flex;flex-direction:column}
 header{display:flex;align-items:center;gap:10px;padding:10px 14px 10px 20px;border-bottom:1px solid var(--color-rule);background:var(--color-titlebar)}
 header :global(.icon){width:18px;height:18px;flex:none}
 h2,h3,h4,p{margin:0}
 h2{font:600 16px/1.3 var(--font-body);flex:1}
 .locale{padding:6px 9px;font-size:13px;color:var(--color-secondary);border-radius:6px}
 .layout{display:grid;grid-template-columns:225px minmax(0,1fr);min-height:0;flex:1}
 .topics{padding:16px 12px;display:flex;flex-direction:column;gap:12px;background:var(--color-sidebar);overflow:auto;border-right:1px solid var(--color-rule)}
 .search{position:relative}
 .search :global(.icon){position:absolute;top:50%;transform:translateY(-50%);left:10px;width:15px;height:15px;color:var(--color-muted);pointer-events:none}
 input,select{width:100%;min-width:0;font:inherit;line-height:1.3;min-height:36px;border:1px solid var(--color-rule);border-radius:7px;background:var(--color-paper);color:var(--color-ink);padding:7px 9px;box-sizing:border-box}
 input{padding-left:32px}
 select{display:none}
 nav{display:grid;gap:2px}
 nav button{font:inherit;text-align:left;white-space:normal;padding:7px 10px;border-radius:7px;color:var(--color-secondary)}
 nav button:hover,.locale:hover{background:var(--color-hover)}
 nav button[aria-current]{background:var(--color-selected);font-weight:600;color:var(--color-ink)}
 small{margin-top:auto;padding:0 10px;color:var(--color-secondary);font-size:var(--text-caption)}
 article{padding:25px 30px;overflow:auto;overscroll-behavior:contain;line-height:1.7}
 h3{font:650 20px/1.4 var(--font-body);outline:none}
 .role{margin:4px 0 15px;color:var(--color-secondary)}
 .route{display:flex;gap:10px;align-items:flex-start;background:var(--color-panel);padding:10px 12px;border-radius:8px}
 .route :global(.icon){width:16px;height:16px;flex:none;margin-top:3px}
 ol{list-style:none;padding:0;margin:20px 0;counter-reset:step}
 li{position:relative;margin-bottom:16px;counter-increment:step}
 ol:not(.faq) li{padding-left:34px}
 ol:not(.faq) li:before{position:absolute;left:0;top:0;content:counter(step);width:23px;text-align:center;font:500 12px/23px var(--font-mono);color:var(--color-ink);background:var(--color-selected);border-radius:50%}
 h4{font-size:14px;font-weight:600}
 li p,.outcome p{margin-top:2px;color:var(--color-secondary)}
 .outcome{border-top:1px solid var(--color-rule)}
 .outcome h4{margin-top:14px}
 .empty{padding:28px}
 .empty button{margin-top:14px}
 :is(button,input,select):focus-visible{outline:2px solid var(--color-focus);outline-offset:2px}
 @media(max-width:680px){
  .enterprise-help{width:calc(100vw - 16px);height:calc(100dvh - 16px);max-height:none}
  header{padding:8px 12px}
  .layout{grid-template-columns:minmax(0,1fr);grid-template-rows:auto minmax(0,1fr)}
  .topics{gap:8px;padding:10px 14px;border-right:0;border-bottom:1px solid var(--color-rule)}
  nav,small{display:none}
  select{display:block}
  article{padding:16px}
  ol:not(.faq) li{padding-left:30px}
  .empty{overflow:auto}
 }
</style>
