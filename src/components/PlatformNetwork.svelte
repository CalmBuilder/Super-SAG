<script lang="ts">
 import {onMount} from 'svelte';
 import Switch from './ui/Switch.svelte';
 import {enterpriseRequest} from '../lib/enterprise-connection';
 import {t} from '../lib/i18n';

 let allowed=false,loading=true,busy=false,error='',active=true;
 async function load(){
  try{const policy=await enterpriseRequest<{allow_lan_api:boolean}>('platform/network');if(active)allowed=policy.allow_lan_api;}
  catch(reason){if(active)error=reason instanceof Error?reason.message:String(reason);}
  finally{if(active)loading=false;}
 }
 async function change(next:boolean){
  if(busy)return;
  busy=true;error='';
  try{await enterpriseRequest('platform/network',{allow_lan_api:next});if(active)allowed=next;}
  catch(reason){if(active){allowed=!next;error=reason instanceof Error?reason.message:String(reason);}}
  finally{if(active)busy=false;}
 }
 onMount(()=>{void load();return()=>{active=false}});
</script>

<section class="settings-group" aria-label={$t('数据源网络')}>
 <div class="setting-row">
  <div><strong>{$t('允许租户数据源访问内网 API')}</strong><p>{$t('开通后，有文件夹写入权限的成员可以连接服务器可访问的内网 API；关闭后相关同步会停止。')}</p></div>
  <Switch checked={allowed} label={$t('允许租户数据源访问内网 API')} disabled={loading||busy} onCheckedChange={change}/>
 </div>
 {#if error}<p class="form-error platform-error" role="alert">{$t(error)}</p>{/if}
</section>

<style>.platform-error{padding:0 16px 16px}</style>
