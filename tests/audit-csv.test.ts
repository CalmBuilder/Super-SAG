import {it,expect} from 'vitest'
import {verifiedAuditCsv} from '../src/lib/audit-csv'

it('checks the wire digest, quoted newlines and exact completion line before saving',async()=>{
 const encode=(s:string)=>new TextEncoder().encode(s).buffer
 const body='id,action\n1,"中""文\n第二行"\n'
 const hash=await crypto.subtle.digest('SHA-256',encode(body))
 const digest=Array.from(new Uint8Array(hash),b=>b.toString(16).padStart(2,'0')).join('')
 const wire=body+'#complete,1,'+digest+'\n'
 expect(await (await verifiedAuditCsv(encode(wire))).text()).toBe(body)
 for(const bad of [body,wire.slice(0,-1),wire+'x',wire.replace('中','西'),wire.replace('complete,1','complete,2')]){
  await expect(verifiedAuditCsv(encode(bad))).rejects.toThrow()
 }
})
