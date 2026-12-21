<script lang="ts">
 import {Button} from 'bits-ui';
 import {t} from '../lib/i18n';
 import {resumeJob,type ResumeTicket} from '../lib/enterprise-connection';
 export let ticket:ResumeTicket|null|undefined;
 export let refresh:()=>Promise<void>;
 let confirm=false,busy=false,failed=false;
 $: if(ticket){confirm=false;failed=false}
 async function resume(){
  if(!ticket||busy)return;
  busy=true;
  try{await resumeJob(ticket);await refresh()}
  catch{failed=true}
  finally{busy=false;confirm=false}
 }
</script>
{#if failed}
 <p role="alert">{$t('请刷新任务并核对权限和凭据。')}</p>
{:else if !ticket}
 <p class="secondary">{$t('任务已停用，请联系创建人核对权限。')}</p>
{:else if confirm}
 <p class="secondary">{$t('请确认来源、保存目录和凭据仍有效。恢复后将沿用原同步计划。')}</p>
 <Button.Root type="button" class="outline" disabled={busy} onclick={()=>confirm=false}>{$t('取消')}</Button.Root>
 <Button.Root type="button" class="primary" disabled={busy} onclick={resume}>{$t('确认恢复任务')}</Button.Root>
{:else}
 <Button.Root type="button" class="outline" onclick={()=>confirm=true}>{$t('恢复任务')}</Button.Root>
{/if}
