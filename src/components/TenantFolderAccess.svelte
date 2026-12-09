<script lang="ts">
 import {onMount} from 'svelte';
 import {Button} from 'bits-ui';
 import {t} from '../lib/i18n';
 import {icon} from '../lib/icons';
 import DirectoryAccess from './DirectoryAccess.svelte';
 import {enterpriseAdministration,type EnterpriseFolder} from '../lib/enterprise-connection';

 let all:EnterpriseFolder[]=[],target:EnterpriseFolder|undefined,error='',loading=true;
 $:folders=all.filter(folder=>folder.level===3);
 function location(folder:EnterpriseFolder){
  const names=[folder.name];
  let parent=folder.parent_id;
  while(parent){
   const next=all.find(item=>item.id===parent);
   if(!next)break;
   names.unshift(next.name);
   parent=next.parent_id;
  }
  return names.join(' / ');
 }
 async function load(){
  loading=true;error='';
  try{all=await enterpriseAdministration<EnterpriseFolder[]>('folders')}
  catch(reason){error=reason instanceof Error?reason.message:String(reason)}
  finally{loading=false;}
 }
 onMount(()=>{void load()});
</script>

<section class="settings-group" aria-label={$t('目录授权')}>
 {#if loading}<p role="status">{$t('正在连接…')}</p>
 {:else if error}<p class="form-error" role="alert">{$t(error)}</p>
 {:else if !folders.length}<p>{$t('没有可管理的文件夹')}</p>
 {:else}
  {#each folders as folder (folder.id)}
   <div class="setting-row">
    <div><strong>{location(folder)}</strong><p>{$t(folder.custom?'独立授权':'继承上级目录')}</p></div>
    <Button.Root type="button" class="outline" onclick={()=>target=folder}>{@html icon('settings')}{$t('目录授权')}</Button.Root>
   </div>
  {/each}
 {/if}
</section>

{#if target}
 <DirectoryAccess mode="permissions" folder={target} onClose={()=>target=undefined} onChanged={load}/>
{/if}
