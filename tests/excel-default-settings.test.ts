// @vitest-environment happy-dom
import {afterEach,expect,it,vi} from 'vitest';
import {mount,tick,unmount} from 'svelte';
import SettingsPanel from '../src/components/Settings.svelte';
import {setLanguage} from '../src/lib/i18n';
import type {Settings} from '../src/lib/types';
const {invoke}=vi.hoisted(()=>({invoke:vi.fn(async()=>[])}));
vi.mock('@tauri-apps/api/core',()=>({invoke}));
vi.mock('@tauri-apps/api/event',()=>({listen:vi.fn(async()=>()=>{})}));
vi.mock('@tauri-apps/plugin-dialog',()=>({open:vi.fn()}));
const base:Settings={language:'zh-CN',answer:{url:'https://example.com/v1',model:'test',models:['test'],has_key:false},jev:{url:'https://example.com/v1',model:'jev',models:[],has_key:false},retrieval:{candidate_k:50,seed_k:10,expansion_term_limit:20,max_hops:1,top_k:10,chunk_chars:512},theme:'light',start_page:'ask',editor_size:15,show_hidden:false,watch:false,excluded:[],timeout_secs:120,answer_context_tokens:65536,answer_output_tokens:2048};
let app:ReturnType<typeof mount>;
afterEach(async()=>{if(app)await unmount(app);document.body.innerHTML='';vi.clearAllMocks()});
it.each([[true,true],[false,false],[undefined,false]] as const)('shows and saves the service choice %s',async(value,shown)=>{
 setLanguage('zh-CN');
 const save=vi.fn(async(_value:Settings)=>{});
 app=mount(SettingsPanel,{target:document.body,props:{value:{...base,index_hidden_excel_rows:value},initial:'files',onSave:save,onClose:vi.fn()}});
 await tick();
 const toggle=document.querySelector<HTMLButtonElement>('[role="switch"][aria-label="筛选数据是否索引"]')!;
 expect(toggle.getAttribute('aria-checked')).toBe(String(shown));
 toggle.click();await tick();
 [...document.querySelectorAll<HTMLButtonElement>('button')].find(button=>button.textContent?.trim()==='保存设置')!.click();
 await vi.waitFor(()=>expect(save).toHaveBeenCalled());
 expect(save.mock.calls[0][0].index_hidden_excel_rows).toBe(!shown);
});
