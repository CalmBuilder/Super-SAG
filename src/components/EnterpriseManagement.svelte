<script lang="ts">
 import Handover from './Handover.svelte';
 import {onMount} from 'svelte';
 import {Button} from 'bits-ui';
 import {t,language} from '../lib/i18n';
 import {icon} from '../lib/icons';
 import type {EnterpriseSession} from '../lib/enterprise-connection';
 import Select from './ui/Select.svelte';
 import ApplicationAccess from './ApplicationAccess.svelte';
 import IdentitySettings from './IdentitySettings.svelte';
 import EnterpriseHelp from './EnterpriseHelp.svelte';
 import type {HelpTopic} from '../lib/enterprise-help';
 import PlatformUsers from './PlatformUsers.svelte';
 import PlatformTenants from './PlatformTenants.svelte';
 import DepartmentConcurrency from './DepartmentConcurrency.svelte';
 import PlatformNetwork from './PlatformNetwork.svelte';
 import TenantOrganizations from './TenantOrganizations.svelte';
 import TenantMembers from './TenantMembers.svelte';
 import TenantFolderAccess from './TenantFolderAccess.svelte';

 export let session:EnterpriseSession;
 export let initial:'users'|'members'|'organizations'|'access';
 export let request_id='';
 export let onBack:()=>void;
 let help:EnterpriseHelp;
 const guides:Record<string,HelpTopic>={identity:'identity',apps:'apps',access:'delegation',organizations:'sharing',folders:'folders',members:'start',users:'start',tenants:'start',network:'faq',concurrency:'concurrency'};
 type Panel={value:string;label:string;glyph:string};
 let page:string=initial,creating=false;
 let root:HTMLElement;
 $:member=session.memberships.find(m=>m.member_id===session.member_id&&m.tenant_id===session.tenant_id&&m.state==='active');
 $:manager=member?.role==='owner'||member?.role==='admin';
 let groups:{title:string;panels:Panel[]}[];
 $:groups=[
  ...(session.is_system_admin?[{title:$t('系统管理'),panels:[
   {value:'users',label:$t('用户管理'),glyph:'chat'},
   {value:'tenants',label:$t('租户管理'),glyph:'folder'},
   {value:'identity',label:$language==='en'?'Single sign-on':'统一身份认证',glyph:'lock'},
   {value:'apps',label:$language==='en'?'Applications':'应用管理',glyph:'plug'},
   {value:'concurrency',label:$language==='en'?'Department concurrency':'部门并发',glyph:'network'},
   {value:'network',label:$t('数据源网络'),glyph:'network'},
  ]}]:[]),
  ...(member?[{title:member.name,panels:[
   {value:'organizations',label:$t('组织'),glyph:'network'},
   {value:'members',label:$t(manager?'成员管理':'我的交接清单'),glyph:'chat'},
   {value:'access',label:$language==='en'?'Application access':'应用授权',glyph:'link'},
   {value:'folders',label:$t('目录授权'),glyph:'folder'},
  ]}]:[]),
 ];
 $:panels=groups.flatMap(group=>group.panels);
 $:active=panels.find(item=>item.value===page)??panels[0];
 function select(value:string){
  if(!value||value===active?.value)return;
  creating=false;
  page=value;
 }
 onMount(()=>{root.focus()});
</script>

<main class="management settings-window" tabindex="-1" bind:this={root} aria-label={$t('企业管理')}>
 <header class="management-head">
  <Button.Root type="button" class="icon-button" aria-label={$t('返回上一层')} title={$t('返回上一层')} onclick={onBack}>{@html icon('back')}</Button.Root>
  <h1>{$t('企业管理')}</h1>
  {#if member}<span title={member.name}>{member.name}</span>{/if}
  <button type="button" class="help-link" onclick={()=>help.open(guides[active?.value]??'start')}>{@html icon('help')}{$language==='en'?'Help center':'帮助中心'}</button>
 </header>
 <div class="settings-form">
  <nav class="settings-nav" aria-label={$t('管理分类')}>
   {#each groups as group}
    <div class="settings-nav-group" role="group" aria-label={group.title}>
     <p class="settings-nav-heading" aria-hidden="true">{group.title}</p>
     {#each group.panels as item}
      <Button.Root type="button" class={active?.value===item.value?'active':''} aria-current={active?.value===item.value?'page':undefined} onclick={()=>select(item.value)}>
       {@html icon(item.glyph)}<span>{item.label}</span>
      </Button.Root>
     {/each}
    </div>
   {/each}
  </nav>
  {#if active}
   <div class="settings-category-picker">
    <Select label={$t('管理分类')} value={active.value} items={panels} onValueChange={select}/>
   </div>
   {#key active.value}
    <section class="settings-content" aria-label={active.label}>
     <div class="management-body">
      {#if active.value!=='organizations'}
      <header class="settings-page-heading">
       <h2>{active.label}</h2>
       {#if active.value==='users'&&!creating}
        <Button.Root type="button" class="outline" onclick={()=>creating=true}>{@html icon('plus')}{$t('开通用户')}</Button.Root>
       {/if}
      </header>
      {/if}
      {#if active.value==='users'}<PlatformUsers bind:creating/>
      {:else if active.value==='tenants'}<PlatformTenants/>
      {:else if active.value==='identity'}<IdentitySettings onHelp={()=>help.open('identity')}/>
      {:else if active.value==='apps'||active.value==='access'}
       {#key session.scope_version}<ApplicationAccess {session} platform={active.value==='apps'} request_id={active.value==='access'?request_id:''}/>{/key}
      {:else if active.value==='concurrency'}<DepartmentConcurrency/>
      {:else if active.value==='network'}<PlatformNetwork/>
      {:else if active.value==='organizations'&&member}<TenantOrganizations {member} {manager}/>
      {:else if active.value==='members'&&member}
       {#if manager}<TenantMembers aclVersion={session.acl_version}/>
       {:else}
        {#key session.acl_version}
         <section class="settings-group"><Handover target={{member_id:member.member_id}}/></section>
        {/key}
       {/if}
      {:else if active.value==='folders'}<TenantFolderAccess aclVersion={session.acl_version}/>
      {/if}
     </div>
    </section>
   {/key}
  {/if}
 </div>
</main>
<EnterpriseHelp bind:this={help}/>

<style>
 .management{display:flex;flex-direction:column;height:100dvh;background:var(--color-panel);color:var(--color-ink);font-family:var(--font-body);outline:none}
 .management-head{display:flex;align-items:center;gap:12px;min-height:56px;padding:0 20px;border-bottom:1px solid var(--color-rule);background:var(--color-titlebar)}
 .management-head h1{font:600 16px/1.4 var(--font-body);margin:0;white-space:nowrap}
 .management-head span{font-size:var(--text-ui);color:var(--color-secondary);overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
 .help-link{margin-left:auto;flex-shrink:0;display:flex;align-items:center;gap:6px;font-size:var(--text-ui);color:var(--color-secondary);padding:6px 8px;border-radius:6px}
 .help-link:hover{background:var(--color-hover);color:var(--color-ink)}
 .help-link:focus-visible{outline:2px solid var(--color-focus)}
 .help-link :global(.icon){width:17px;height:17px}
 .management .settings-form{grid-template-columns:clamp(184px,18vw,240px) minmax(0,1fr);grid-template-rows:minmax(0,1fr)}
 .management .settings-nav{padding-top:22px}
 .management .settings-category-picker{display:none}
 .management :global(button.outline .icon),.management :global(button.primary .icon){width:16px;height:16px;margin-right:5px}
 .management-body{max-width:1024px;margin:0 auto}
 .management :global(.settings-page-heading){display:flex;align-items:center;justify-content:space-between;gap:10px;flex-wrap:wrap;margin-bottom:18px}
 .management :global(.settings-page-heading h2){margin:0}
 .management .settings-content{min-width:0;overflow:auto;overflow-wrap:anywhere}
 @media(max-width:680px){
  .management-head{padding:0 10px;gap:8px}
  .management-head h1{min-width:0;white-space:normal}
  .management-head span{max-width:30%}
  .help-link{font-size:13px;padding-inline:4px}
  .management .settings-form{grid-template-columns:minmax(0,1fr);grid-template-rows:auto minmax(0,1fr)}
  .management .settings-category-picker{display:block;margin:16px 16px 0}
  .management :global(.settings-page-heading h2){display:none}
  .management :global(.settings-page-heading:not(:has(button))){display:none}
  .management .settings-content{padding:16px}
  .management-body :global(.setting-row){flex-wrap:wrap}
 }
</style>
