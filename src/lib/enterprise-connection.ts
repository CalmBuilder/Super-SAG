import type {
  Candidate, ChatImage, Conversation, Document, Draft, Entry, FileInfo, IndexHistory,
  IndexStatus, NoteDetail, NoteSummary, Progress, QueryOutput, QuickSearchHit, Root, SearchPagination, SearchSummaryResult, Settings,
} from './types'
import { dirname, sharedPath } from './domain'
import { consumeWebEvents, requestId } from './web-connection'
import type { ExploreDocument, ExploreEvidence, ExploreGraphData, ExploreOverview } from './explore'
import type { OnlineSource } from './online-import'
import type { FoldDocument, FoldResult } from './document-fold'

export const enterprise = typeof document !== 'undefined' && document.documentElement.hasAttribute('data-sag-enterprise')

export type Membership = {
  tenant_id: string
  member_id: string
  name: string
  role: 'owner' | 'admin' | 'member'
  state: 'active' | 'invited'
}

export type EnterpriseSession = {
  login: string
  tenant_id: string | null
  member_id: string | null
  scope_version: number
  acl_version: number | null
  is_system_admin: boolean
  memberships: Membership[]
}

export type EnterpriseMember = { id: string; login: string; role: Membership['role']; state: Membership['state']; acl_version: number }
export type EnterpriseFolder = { id: string; parent_id: string | null; name: string; level: number; custom: boolean; can_download_original: boolean }
export type EnterpriseFile = { id: string; folder_id: string; name: string; revision: number }
type RemovedFolder = { id: string; path: string }
type WorkspaceFile = EnterpriseFile & { sha256: string; indexed: FileInfo | null; converted?: boolean }
type MemberPreferences = Pick<Settings,'theme'|'language'|'editor_size'|'editor_open_mode'|'notes'|'show_answer_sources'> & {
  model_profiles: Record<string,{reasoning_effort?:NonNullable<Settings['model_profiles']>[string]['reasoning_effort']}>
}
type Workspace = { folders: EnterpriseFolder[]; files: WorkspaceFile[]; roots: Root[]; status: IndexStatus; settings: Settings; preferences: MemberPreferences | null; configurable: boolean; reasoning_levels?: Settings['reasoning_levels'] }
type Resource = { path: string; source: string; entry: Entry }
export type SharedFile = {
  file_id:string; name:string; source_name:string; folder_name:string; revision:number; indexed_sha256:string
  organizations:{name:string;role:'viewer'|'editor'|'admin'}[]
}
type SharedView = {version?:string; entries:Map<string,SharedFile & Resource>; request?:Promise<void>}
type Snapshot = {
  shared: SharedView
  data: Workspace
  byId: Map<string, Resource>
  byPath: Map<string, string>
  folders: Map<string, EnterpriseFolder>
  files: Map<string, WorkspaceFile>
}
type Connection = {
  shared: SharedView
  session: EnterpriseSession
  lifetime: AbortController
  jobs: Map<string, AbortController>
  snapshot?: Snapshot
  pending?: Promise<Snapshot>
  until: number
  undo?: string
}

export class EnterpriseError extends Error {
  constructor(readonly status: number, message: string, readonly code?: string) { super(message) }
}

export function handoverError(reason: unknown) {
  if (reason instanceof EnterpriseError) {
    return reason.code === 'conflict' ? '信息已变化，请重新打开并核对。' : reason.message
  }
  return '操作结果未确认，请核对清单和审计记录后再操作。'
}

const events = new EventTarget()
let connection: Connection | undefined

export function enterpriseListen<T>(name: string, handler: (event: {payload: T}) => void) {
  const listener = (event: Event) => handler({ payload: (event as CustomEvent<T>).detail })
  events.addEventListener(name, listener)
  return () => events.removeEventListener(name, listener)
}

function emit(name: string, payload?: unknown) {
  events.dispatchEvent(new CustomEvent(name, { detail: payload }))
}

export function enterEnterprise(session?: EnterpriseSession) {
  connection?.lifetime.abort()
  connection = session?.tenant_id ? { session, shared:{entries:new Map()}, lifetime: new AbortController(), jobs: new Map(), until: 0 } : undefined
  if (connection) void watchWorkspace(connection)
}

export function enterpriseStorage(key: string) {
  const session = connection?.session
  return session ? key + '.' + session.tenant_id + '.' + session.member_id : key
}

export function enterpriseHeaders(session?: EnterpriseSession): Record<string, string> {
  return session?.tenant_id ? {
    'X-Sag-Tenant': session.tenant_id,
    'X-Sag-Scope': String(session.scope_version),
  } : {}
}

function signalFor(scope: Connection, other?: AbortSignal) {
  return other ? AbortSignal.any([scope.lifetime.signal, other]) : scope.lifetime.signal
}

function endpoint(path: string, params: Record<string, string>) {
  return path + '?' + new URLSearchParams(params)
}

async function responseError(response: Response) {
  const value = await response.json().catch(() => undefined)
  const code = value?.error?.code
  const seconds = Number(response.headers.get('Retry-After'))
  if (response.status === 429 && Number.isSafeInteger(seconds) && seconds > 0) {
    if (code === 'account_cooldown') return new EnterpriseError(429, `此账号暂时无法验证口令，请在 ${seconds} 秒后重试。`, code)
    if (code === 'busy' && seconds === 1) return new EnterpriseError(429, '服务繁忙，请在 1 秒后重试。', code)
  }
  return new EnterpriseError(response.status, value?.error?.message ?? '无法完成操作', code)
}

async function retrieve(path: string, session: EnterpriseSession | undefined, body?: BodyInit,
  signal?: AbortSignal, type = 'application/json', method?: 'PUT' | 'DELETE') {
  const headers = enterpriseHeaders(session)
  if (body !== undefined) headers['Content-Type'] = type
  const response = await fetch('/enterprise/' + path, {
    credentials: 'same-origin', cache: 'no-store', method: method ?? (body === undefined ? 'GET' : 'POST'),
    headers, body, signal,
  })
  if (!response.ok) {
    const error = await responseError(response)
    if (connection?.session === session && (error.status === 401 || error.code === 'scope_changed' ||
      (error.status === 403 || error.status === 404) && /^(file\/download|figure)\?/.test(path))) {
      emit('enterprise-session-changed')
    }
    throw error
  }
  return response
}

async function watchWorkspace(scope: Connection) {
  const signal = scope.lifetime.signal
  const refresh = async () => {
    await scope.pending?.catch(() => {})
    if (signal.aborted) return
    changed(scope)
    emit('data-changed')
  }
  let reconnectDelay = 500
  while (!signal.aborted) {
    try {
      const response = await retrieve('events', scope.session, undefined, signal)
      reconnectDelay = 500
      void (async () => {
        await refresh()
        if (signal.aborted) return
        // A permissions change closes the previous event stream. Re-read both
        // member history and settings on reconnect, including after a reset.
        emit('history-changed')
        emit('settings-changed')
      })()
      await consumeWebEvents(response, event => {
        if (event === 'data-changed') void refresh()
        if (event === 'settings-changed') {
          void (async () => {
            await scope.pending?.catch(() => {})
            if (signal.aborted) return
            changed(scope)
            emit('settings-changed')
          })()
        }
      })
    } catch (error) {
      if (signal.aborted || error instanceof EnterpriseError && (error.status === 401 || error.code === 'scope_changed')) return
      // Busy event streams must not retry faster than the server's Retry-After.
      if (error instanceof EnterpriseError && error.status === 429) {
        reconnectDelay = Math.min(8000, reconnectDelay * 2)
      }
    }
    if (!signal.aborted) await new Promise(resolve => setTimeout(resolve, reconnectDelay))
  }
}

async function decode<T>(response: Response, signal?: AbortSignal): Promise<T> {
  const value = await response.json()
  signal?.throwIfAborted()
  return value as T
}

export async function enterpriseRequest<T>(path: string, body?: unknown, session?: EnterpriseSession, signal?: AbortSignal) {
  return decode<T>(await retrieve(path, session, body === undefined ? undefined : JSON.stringify(body), signal), signal)
}

function scoped<T>(scope: Connection, path: string, body?: unknown, signal?: AbortSignal) {
  return enterpriseRequest<T>(path, body, scope.session, signalFor(scope, signal))
}

function current() {
  if (!connection) throw new Error('请选择知识库')
  return connection
}

function makeSnapshot(data: Workspace, shared: SharedView): Snapshot {
  const byId = new Map<string, Resource>(), byPath = new Map<string, string>()
  const folders = new Map(data.folders.map(folder => [folder.id, folder]))
  const files = new Map(data.files.map(file => [file.id, file]))
  const add = (id: string, parent: string, name: string, directory: boolean, converted = false) => {
    let source = parent + '/' + name
    if (byPath.has(source)) source += ' (' + id + ')'
    const path = converted ? dirname(source) + '/.sag-converted/' + source.slice(dirname(source).length + 1) + '.md' : source
    byId.set(id, {path, source, entry:{path:source, name, directory, symlink:false}})
    byPath.set(source, id)
    byPath.set(path, id)
  }
  function addFolder(folder: EnterpriseFolder): string {
    const previous = byId.get(folder.id)
    if (previous) return previous.path
    const parent = folder.parent_id ? folders.get(folder.parent_id) : undefined
    add(folder.id, parent ? addFolder(parent) : '', folder.name, true)
    return byId.get(folder.id)!.path
  }
  for (const folder of folders.values()) addFolder(folder)
  for (const file of files.values()) {
    const parent = byId.get(file.folder_id)
    if (parent) add(file.id, parent.path, file.name, false, Boolean(file.converted || file.indexed?.source_path))
  }
  return {data, byId, byPath, folders, files, shared}
}

async function snapshot(scope: Connection, fresh = false) {
  if (fresh && scope.pending) await scope.pending.catch(() => {})
  if (scope.pending) return scope.pending
  if (!fresh && scope.snapshot && Date.now() < scope.until) return scope.snapshot
  scope.pending = (async () => {
    const data = await scoped<Workspace>(scope, 'workspace')
    const view = makeSnapshot(data,scope.shared)
    scope.snapshot = view
    scope.until = Date.now() + 450
    return view
  })().finally(() => { scope.pending = undefined })
  return scope.pending
}

export async function refreshEnterpriseAccess(next: EnterpriseSession) {
  const scope = current()
  const before = scope.snapshot
  const after = await snapshot(scope, true)
  const lost = before && (
    [...before.folders].some(([id, folder]) => {
      const updated = after.folders.get(id)
      return (updated?.level ?? 0) < folder.level || (folder.can_download_original && !updated?.can_download_original)
    }) ||
    [...before.files].some(([id, file]) => after.files.get(id)?.revision !== file.revision)
  )
  if (lost) return true
  scope.session = next
  emit('data-changed')
  return false
}

function changed(scope: Connection) {
  scope.until = 0
}

// Shared resources are never placed in the writable workspace or the local tree.
function sharedItem(view:Snapshot, path:string){
  const item=view.shared.entries.get(path.split('/',1)[0])
  if(!item||item.path!==path)throw new Error('共享范围已变化，请重新选择资料。')
  return item
}

function readable(view:Snapshot,id:string){
  return view.byId.get(id)??view.shared.entries.get(id)
}

async function loadShared(scope:Connection) {
  const shared=scope.shared
  if(shared.request)return shared.request
  shared.request=(async()=>{
    const data=await scoped<{files:SharedFile[];version?:string}>(scope,'shared')
    const entries=new Map<string,SharedFile & Resource>()
    for(const file of data.files){
      const label=(value:string)=>value.replace(/[\\/]/g,'／')
      const path=[file.file_id,label(file.source_name),label(file.folder_name),file.name].join('/')
      entries.set(file.file_id,{...file,path,source:path,entry:{path,name:file.name,directory:false,symlink:false}})
    }
    const lost=[...shared.entries.keys()].some(id=>!entries.has(id))
    shared.entries=entries
    shared.version=data.version
    if(lost)emit('shared-invalidated')
  })().finally(()=>{shared.request=undefined})
  return shared.request
}

export async function enterpriseSharedFiles(){
  const scope=current()
  await loadShared(scope)
  scope.lifetime.signal.throwIfAborted()
  return [...scope.shared.entries.values()]
}

export async function refreshSharedAccess(){
  const scope=connection, shared=scope?.shared
  const version=shared?.version
  if(!scope||!shared||!version||shared.request)return
  const currentVersion=await scoped<{version:string}>(scope,'shared/version')
  if(version!==currentVersion.version&&version===shared.version&&!shared.request){
    shared.entries.clear()
    shared.version=undefined
    emit('shared-invalidated')
  }
}

function resource(view: Snapshot, key: string) {
  if(sharedPath(key))return sharedItem(view,key).file_id
  const id = view.byPath.get(key)
  if (!id) throw new Error('当前范围内找不到该资源')
  return id
}

function pathFor(view: Snapshot, id: string) {
  return readable(view,id)?.path ?? ''
}

export function enterpriseLevel(path: string) {
  const view = connection?.snapshot
  if (!view) return 0
  const id = view.byPath.get(path)
  if (!id) return 0
  const folder = view.folders.get(id) ?? view.folders.get(view.files.get(id)?.folder_id ?? '')
  return folder?.level ?? 0
}

export function enterpriseCanCreate(path: string) {
  if (path) return enterpriseLevel(path) >= 2
  return connection?.session.memberships.some(member => member.member_id === connection?.session.member_id && member.role !== 'member') ?? false
}

export function enterpriseMembership() {
  const session = connection?.session
  return session?.memberships.find(member => member.member_id === session.member_id)
}

export function enterpriseIsSystemAdmin() {
  return connection?.session.is_system_admin ?? false
}

export function enterpriseCanConfigure() {
  return connection?.snapshot?.data.configurable ?? false
}

export function notifyEnterpriseSessionChanged() {
  emit('enterprise-session-changed')
}

function folderFor(view: Snapshot, path: string) {
  const id = resource(view, path)
  const folder = view.folders.get(id)
  if (!folder) throw new Error('请选择文件夹')
  return folder
}

function fileFor(view: Snapshot, path: string) {
  const file = view.files.get(resource(view, path))
  if (!file) throw new Error('请选择文件')
  return file
}

function projectedCandidate(view: Snapshot, value: Candidate): Candidate {
  if (value.path.startsWith("sag-help/")) return value
  const item = readable(view,value.path)
  return {
    ...value, path: item?.path ?? 'unavailable:' + value.path,
    source_path: value.source_path ? item?.source : undefined,
  }
}

function projectedChat(view: Snapshot, chat: Conversation): Conversation {
  const path = (id: string) => pathFor(view, id) || 'unavailable:' + id
  return { ...chat, messages: chat.messages.map(message => ({
    ...message, evidence: message.evidence.map(item => projectedCandidate(view, item)),
    scope: message.scope.map(path), references: message.references.map(path),
    note_path: message.note_path ? pathFor(view,message.note_path) || null : null,
  })) }
}

function projectedNoteSummary(view: Snapshot, note: NoteSummary): NoteSummary {
  return {...note,path:pathFor(view,note.path),scope:note.scope?.map(id=>pathFor(view,id)).filter(Boolean)}
}

function projectedNote(view: Snapshot, note: NoteDetail): NoteDetail {
  return {summary:projectedNoteSummary(view,note.summary),sources:note.sources.map(status=>({...status,
    source:{...status.source,path:pathFor(view,status.source.path),
      display_path:status.source.display_path ? view.byId.get(status.source.display_path)?.source : undefined}}))}
}

function projectedExploreDocument(view: Snapshot, document: ExploreDocument): ExploreDocument {
  return {...document,path:pathFor(view,document.path)}
}

function indexStatus(view: Snapshot): IndexStatus {
  const status = view.data.status
  const path = (id: string) => view.byId.get(id)?.source ?? ''
  return { ...status,
    tasks: status.tasks.map(task => ({ ...task, path:path(task.path), files:task.files.map(path).filter(Boolean),
      conversions:task.conversions?.map(item => ({ ...item, path:path(item.path) })) })),
    conversion_states: status.conversion_states?.map(state => ({ ...state, source:path(state.source), root:path(state.root) })),
    failed_documents: status.failed_documents?.map(file => ({ ...file, path:path(file.path), root:path(file.root) })),
  }
}

type SearchOutput = {
  hits: { candidate?: Candidate; resource_id?: string }[]
  pagination: SearchPagination
  terms: string[]
  elapsed_ms?: number
}
type Query = {
  id: string; kind: string; question: string; scope: string[]; references: string[]
  images: string[]; model: string; conversation_id: string | null; replace_from?: number | null
}
type AnswerFrame = {
  type: 'append' | 'replace' | 'reasoning' | 'status' | 'complete' | 'error'
  text: string; stage?: string; count?: number; block?: Progress['reasoning_block']; tool?: Progress['tool']
  message?: string; code?: string
  value?: { conversation: Conversation; undo?: string }
}

async function runJob<T>(scope: Connection, id: string, work: (signal: AbortSignal) => Promise<T>) {
  const controller = new AbortController()
  scope.jobs.set(id, controller)
  try { return await work(signalFor(scope, controller.signal)) }
  finally { scope.jobs.delete(id) }
}

async function foldDocument(scope: Connection, view: Snapshot, id: string, path: string,
  sourceHash: string, document: FoldDocument, signal: AbortSignal): Promise<FoldResult> {
  const resourceId = view.byPath.get(path)
  const file = resourceId ? view.files.get(resourceId) : undefined
  const target = file
    ? {file_id:file.id,revision:file.revision,source_hash:sourceHash}
    : {folder_id:folderFor(view,dirname(path)).id}
  const response = await retrieve('file/fold', scope.session, JSON.stringify({...target,document}), signal)
  const reader = response.body!.pipeThrough(new TextDecoderStream()).getReader()
  let pending = ''
  try {
    while (true) {
      const {done,value} = await reader.read()
      signal.throwIfAborted()
      if (done) break
      const lines = (pending + value).split('\n')
      pending = lines.pop() ?? ''
      for (const line of lines) {
        if (!line) continue
        const frame = JSON.parse(line) as {type:string;stage?:string;percent?:number;message?:string;value?:FoldResult}
        if (frame.type === 'error') throw new Error(frame.message ?? '折叠未完成')
        if (frame.type === 'complete' && frame.value) return frame.value
        if (frame.type === 'progress') emit('document-fold-progress',{id,stage:frame.stage,percent:frame.percent})
      }
    }
  } finally {
    await reader.cancel().catch(() => undefined)
    reader.releaseLock()
  }
  throw new Error('折叠已停止，请确认当前租户和权限')
}

async function ask(scope: Connection, view: Snapshot, query: Query, signal: AbortSignal): Promise<QueryOutput> {
  const preferences: Partial<MemberPreferences> = scope.snapshot?.data.preferences ?? {}
  const reasoning_effort = preferences.model_profiles?.[query.model]?.reasoning_effort
  const body = { question:query.question, conversation_id:query.conversation_id, help:query.kind==='ask_help', reasoning_effort,
    scope:query.scope.map(path => resource(view, path)), references:query.references.map(path => resource(view, path)),
    images:query.images, model:query.model, replace_from:query.replace_from }
  const response = await retrieve('ask', scope.session, JSON.stringify(body), signal)
  const reader = response.body!.pipeThrough(new TextDecoderStream()).getReader()
  let pending = ''
  try {
    while (true) {
      const {done, value} = await reader.read()
      signal.throwIfAborted()
      if (done) break
      const lines = (pending + value).split('\n')
      pending = lines.pop() ?? ''
      for (const line of lines) {
        if (!line) continue
        const frame: AnswerFrame = JSON.parse(line)
        if (frame.type === 'error') throw new Error(frame.message ?? '问答未完成')
        if (frame.type === 'complete' && frame.value?.conversation) {
          scope.undo = frame.value.undo
          return {conversation:projectedChat(view, frame.value.conversation), terms:[], results:[], trace:[]}
        }
        const progress: Progress = { id:query.id, stage:frame.stage ?? frame.text, count:frame.count ?? 0,
          delta:frame.type === 'append' || frame.type === 'replace' ? frame.text : null,
          replace:frame.type === 'replace', reasoning_delta:frame.type === 'reasoning' ? frame.text : undefined,
          reasoning_block:frame.block, tool:frame.tool }
        emit('query-progress', progress)
      }
    }
  } finally {
    await reader.cancel().catch(() => undefined)
    reader.releaseLock()
  }
  emit('enterprise-session-changed')
  throw new Error('问答已停止，请确认当前租户和权限')
}

async function summarize(scope: Connection, view: Snapshot, id: string, question: string,
  candidates: Candidate[], signal: AbortSignal): Promise<SearchSummaryResult> {
  const tickets = candidates.map(candidate => {
    if (!candidate.summary_ticket) throw new Error('搜索结果已过期，请重新搜索')
    return candidate.summary_ticket
  })
  const model = view.data.settings.search_summary_model || view.data.settings.answer.model
  const reasoning_effort = view.data.preferences?.model_profiles?.[model]?.reasoning_effort
  const response = await retrieve('summary', scope.session, JSON.stringify({question,tickets,reasoning_effort}), signal)
  const reader = response.body!.pipeThrough(new TextDecoderStream()).getReader()
  let pending = ''
  try {
    while (true) {
      const {done, value} = await reader.read()
      signal.throwIfAborted()
      if (done) break
      const lines = (pending + value).split('\n')
      pending = lines.pop() ?? ''
      for (const line of lines) {
        if (!line) continue
        const frame = JSON.parse(line) as {type:string;text?:string;message?:string;value?:SearchSummaryResult}
        if (frame.type === 'error') throw new Error(frame.message ?? '搜索总结未完成')
        if (frame.type === 'complete' && frame.value) {
          return {...frame.value,evidence:frame.value.evidence.map(candidate => projectedCandidate(view,candidate))}
        }
        if (frame.type === 'append') emit('query-progress',{id,stage:'正在总结搜索结果',count:0,delta:frame.text,replace:false})
      }
    }
  } finally {
    await reader.cancel().catch(() => undefined)
    reader.releaseLock()
  }
  throw new Error('搜索总结未完成')
}

async function readDocument(scope: Connection, view: Snapshot, key: string, hash?: string) {
  if(sharedPath(key)){
    const item=sharedItem(view,key)
    const params={file_id:item.file_id,revision:String(item.revision),indexed_sha256:hash||item.indexed_sha256}
    const doc=await scoped<Document>(scope,endpoint('file/preview',params))
    sharedItem(view,key)
    return {id:doc.id,name:doc.name,body:doc.body,hash:doc.hash,path:key}
  }
  const file = fileFor(view, key), item = view.byId.get(file.id)!
  const params = {file_id:file.id, revision:String(file.revision), ...(hash ? {indexed_sha256:hash} : {})}
  const value = await scoped<Document & {converted:boolean}>(scope, endpoint('file/preview', params))
  return {id:value.id, name:value.name, body:value.body, hash:value.hash,
    path:value.converted ? item.path : item.source, source_path:value.converted ? item.source : undefined}
}

async function upload(scope: Connection, folder_id: string, name: string, bytes: Blob,
  signal?: AbortSignal, replace?: EnterpriseFile) {
  const target = {folder_id, name, operation_id:crypto.randomUUID(),
    replace:replace ? {file_id:replace.id,revision:replace.revision} : undefined}
  const cancel = signalFor(scope, signal)
  const response = await retrieve(endpoint('upload', {target:JSON.stringify(target)}), scope.session,
    bytes, cancel, 'application/octet-stream')
  changed(scope)
  return decode<EnterpriseFile>(response, cancel)
}

async function createFolder(scope: Connection, name: string, parent_id: string | null, operation_id = crypto.randomUUID()) {
  const manager_id = parent_id ? undefined : scope.session.member_id
  const value = await scoped<{folder_id:string}>(scope, 'folder/create', { operation_id, parent_id, name, manager_id })
  changed(scope)
  return value.folder_id
}

export async function uploadEnterpriseSelection(folder: string, path: string, file: File, signal: AbortSignal) {
  const scope = current()
  let view = await snapshot(scope), parent = folderFor(view, folder)
  const parts = path.split('/'), name = parts.pop()!
  for (const part of parts) {
    signal.throwIfAborted()
    let child = view.data.folders.find(item => item.name === part && item.parent_id === parent.id)
    if (!child) {
      const id = await createFolder(scope, part, parent.id)
      view = await snapshot(scope, true)
      child = view.folders.get(id)
    }
    if (!child) throw new Error('当前范围内找不到该文件夹')
    parent = child
  }
  await upload(scope, parent.id, name, file, signal)
}

export async function uploadEnterprisePhoto(file: File): Promise<ChatImage> {
  const scope = current(), signal = signalFor(scope)
  const response = await retrieve(endpoint('attachment', {name:file.name || 'photo'}), scope.session, file, signal, 'application/octet-stream')
  const image = await decode<ChatImage>(response, signal)
  return { ...image, path:'attachment:' + image.id }
}

export async function enterpriseFolder(path: string) {
  return folderFor(await snapshot(current()), path)
}

export function enterpriseOriginal(path: string): EnterpriseFile | undefined {
  const view = connection?.snapshot
  const file = view?.files.get(view.byPath.get(path) ?? '')
  return file && view?.folders.get(file.folder_id)?.can_download_original ? file : undefined
}

export async function enterpriseFile(path: string) {
  return fileFor(await snapshot(current()), path)
}

export async function replaceEnterpriseFile(file: EnterpriseFile, selected: File, signal?: AbortSignal) {
  const scope = current()
  await upload(scope, file.folder_id, file.name, selected, signal, file)
}

export async function downloadEnterpriseFile(file: EnterpriseFile) {
  const scope = current(), signal = signalFor(scope)
  const result = await retrieve(endpoint('file/download', {file_id:file.id, revision:String(file.revision)}), scope.session, undefined, signal)
  const data = await result.blob()
  signal.throwIfAborted()
  if (data.size !== Number(result.headers.get('content-length'))) throw new Error('文件下载未完成')
  const url = URL.createObjectURL(data)
  const link = document.createElement('a')
  link.href = url
  link.download = file.name
  link.click()
  setTimeout(() => URL.revokeObjectURL(url), 1000)
}

export async function editEnterpriseFolder(folder: EnterpriseFolder, action: 'rename' | 'delete', name?: string) {
  const scope = current()
  await scoped(scope, 'folder/' + action, {folder_id:folder.id, ...(action === 'rename' ? {name} : {})})
  changed(scope)
  return action === 'rename' ? pathFor(await snapshot(scope, true), folder.id) : ''
}

export async function enterpriseFileAction(file: EnterpriseFile, action: 'remove' | 'restore' | 'delete' | 'reindex') {
  const scope = current()
  await scoped(scope, 'file/action', { file_id:file.id, revision:file.revision, action })
  changed(scope)
}

async function removedFiles(scope: Connection, view: Snapshot) {
  const files = await scoped<EnterpriseFile[]>(scope, 'files/removed')
  const removed = files.flatMap(file => {
    const parent = view.byId.get(file.folder_id)?.source
    return parent ? [{path:parent + '/' + file.name, file}] : []
  })
  scope.lifetime.signal.throwIfAborted()
  return removed
}

async function removedEntries(scope: Connection, view: Snapshot) {
  const [files, folders] = await Promise.all([removedFiles(scope, view), scoped<RemovedFolder[]>(scope, 'folders/removed')])
  const entries: Array<{path:string;file?:EnterpriseFile;folder?:RemovedFolder}> = [
    ...files, ...folders.map(folder => ({path:folder.path,folder})),
  ]
  entries.sort((a,b) => a.path.localeCompare(b.path) || (a.file?.id ?? a.folder!.id).localeCompare(b.file?.id ?? b.folder!.id))
  const seen = new Set<string>()
  for (const entry of entries) {
    const base = entry.path, id = entry.file?.id ?? entry.folder!.id
    let counter = 0
    while (seen.has(entry.path)) entry.path = `${base} (${id}, ${++counter})`
    seen.add(entry.path)
  }
  return entries
}

export async function enterpriseAdministration<T>(path: string, body?: unknown, method?: 'PUT' | 'DELETE', cancel?: AbortSignal) {
  const scope = current()
  const signal = signalFor(scope, cancel)
  const encoded = body === undefined ? undefined : JSON.stringify(body)
  return decode<T>(await retrieve(path, scope.session, encoded, signal, 'application/json', method), signal)
}

export function takeEnterpriseUndo() {
  const scope = current(), undo = scope.undo
  scope.undo = undefined
  return undo
}

export async function readEnterpriseQuestionDraft() {
  const scope = current()
  const value = await scoped<{question:string;images:string[]}>(scope, 'draft')
  const photos = await Promise.all(value.images.map(async id => {
    try {
      const photo = await scoped<{id:string;name:string}>(scope, endpoint('attachment', {image_id:id}))
      return {...photo,path:'attachment:'+id}
    } catch { return null }
  }))
  return {question:value.question,images:photos.filter(photo=>photo!==null)}
}

export function saveEnterpriseQuestionDraft(question: string, images: string[]) {
  return scoped(current(), 'draft', {question, images})
}

export async function enterpriseOperation<T>(command: string, args: Record<string, unknown> = {}): Promise<T> {
  const scope = current()
  if (command === 'cancel_query') {
    scope.jobs.get(String(args.id))?.abort()
    return undefined as T
  }
  if (command === 'web_library') return '/' as T
  if (command === 'list_removed_directories') return [] as T
  const view = await snapshot(scope)
  const key = String(args.path ?? '')
  let value: unknown
  switch (command) {
    case 'fold_document':
      value = await runJob(scope,String(args.id),signal => foldDocument(scope,view,String(args.id),key,
        String(args.sourceHash ?? ''),args.document as FoldDocument,signal))
      break
    case 'get_folder_index_options':
      value = await scoped(scope, endpoint('folder/index', {folder_id:folderFor(view,key).id}))
      break
    case 'save_folder_index_options':
      await scoped(scope, 'folder/index', {folder_id:folderFor(view,key).id,options:args.options,rebuild:args.rebuild})
      changed(scope)
      value = undefined
      break
    case 'enterprise_online_destinations':
      value = [...view.folders.values()].filter(folder => folder.level >= 2).flatMap(folder => {
        const path = pathFor(view, folder.id)
        return path ? [{path, name:folder.name, status:'ready', count:0, error:null}] : []
      })
      break
    case 'enterprise_artifact_sources':
      value = [...view.folders.values()].filter(folder => folder.level >= 1).flatMap(folder => {
        const path = pathFor(view, folder.id)
        return path ? [{path, name:folder.name, status:'ready', count:0, error:null}] : []
      })
      break
    case 'agent_artifacts': {
      type Source = {directory:string|null}
      type ArtifactOptions = {sources:Source[];destination:string}
      const action = structuredClone(args.action) as {type:string;options?:ArtifactOptions}
      if (action.type === 'scan' && action.options) {
        for (const source of action.options.sources) {
          if (!source.directory) throw new Error('请选择一个已接入的文件夹')
          const id = resource(view,source.directory)
          if ((view.folders.get(id)?.level ?? 0) < 1) throw new Error('当前范围内找不到该资源')
          source.directory=id
        }
        const id=resource(view,action.options.destination)
        if ((view.folders.get(id)?.level ?? 0) < 2) throw new Error('请选择有写入权限的文件夹')
        action.options.destination=id
      }
      const result=await scoped<unknown>(scope,'artifacts',action)
      if (result && typeof result === 'object') {
        if ('options' in result) {
          const state=result as {options:ArtifactOptions;default_destination:string}
          for (const source of state.options.sources) source.directory=source.directory ? pathFor(view,source.directory) || null : null
          state.options.destination=state.options.destination ? pathFor(view,state.options.destination) : ''
          state.default_destination=state.default_destination ? pathFor(view,state.default_destination) : ''
        }
        if ('candidates' in result && Array.isArray(result.candidates)) {
          for (const item of result.candidates as Array<{path:string}>) item.path=pathFor(view,item.path)
        }
      }
      changed(scope)
      value=result
      break
    }
    case 'online_import': {
      type Source = OnlineSource & {_enterprise_folder_id?:string; _enterprise_source_name?:string}
      const action = structuredClone(args.action) as {action:string; source?:Source; connection?:string|null; request?:{action:string; directory?:string}}
      if (action.action === 'save' && action.source) {
        const source = action.source
        const folder = source._enterprise_folder_id ?? resource(view, source.directory)
        if ((view.folders.get(folder)?.level ?? 0) < 2) throw new Error('请选择有写入权限的文件夹')
        source.directory = folder
        delete source._enterprise_folder_id
        delete source._enterprise_source_name
      }
      if (action.action === 'apify' && action.request?.action === 'save_connection' && !action.connection) {
        const folder = resource(view, action.request.directory ?? '')
        if ((view.folders.get(folder)?.level ?? 0) < 2) throw new Error('请选择有写入权限的文件夹')
        action.request.directory = folder
      }
      const result = await scoped<unknown>(scope, 'online', action)
      const project = (source:Source) => {
        const folder = source.directory
        source._enterprise_folder_id = folder
        source.directory = pathFor(view, folder) + '/' + (source._enterprise_source_name ?? '')
      }
      if (result && typeof result === 'object') {
        if ('sources' in result && Array.isArray(result.sources)) {
          for (const row of result.sources as Array<{source:Source}>) project(row.source)
        } else if ('directory' in result && 'id' in result) project(result as Source)
        else if ('directory' in result && '_enterprise_source_name' in result) {
          const output = result as {directory:string;_enterprise_source_name:string}
          output.directory = pathFor(view,output.directory) + '/' + output._enterprise_source_name
        }
      }
      changed(scope)
      value = result
      break
    }
    case 'list_notes': {
      const notes = await scoped<NoteSummary[]>(scope,'notes')
      const prefix = args.scope ? String(args.scope).replace(/\/$/,'') + '/' : ''
      value = notes.map(note=>projectedNoteSummary(view,note))
        .filter(note=>note.path && (!prefix || note.path.startsWith(prefix)))
      break
    }
    case 'get_note': {
      const file = fileFor(view,key)
      value = projectedNote(view,await scoped<NoteDetail>(scope,endpoint('note',{file_id:file.id})))
      break
    }
    case 'verify_notes': {
      const files = (args.paths as string[]).map(path=>fileFor(view,path).id)
      const notes = await scoped<NoteSummary[]>(scope,'notes/verify',{files})
      value = notes.map(note=>projectedNoteSummary(view,note))
      break
    }
    case 'save_note': {
      if (args.expectedHash) throw new Error('当前笔记位置已有同名文件')
      const target = String(args.target || pathFor(view,view.data.roots[0]?.path ?? '') || '')
      const folder = folderFor(view,target)
      const note = await scoped<NoteDetail>(scope,'note/save',{conversation_id:args.conversationId,
        message_index:args.messageIndex,folder_id:folder.id,file_name:args.fileName || null,operation_id:requestId()})
      changed(scope)
      const updated = await snapshot(scope,true)
      value = projectedNote(updated,note)
      if (args.remember) {
        const settings = updated.data.settings
        const previous = updated.data.preferences
        const model_profiles = previous?.model_profiles ?? Object.fromEntries(Object.entries(settings.model_profiles ?? {}).map(([model,profile])=>
          [model,{reasoning_effort:profile.reasoning_effort}]))
        try {
          await scoped(scope,'settings/preferences',{theme:previous?.theme ?? settings.theme,language:previous?.language ?? settings.language,
            editor_size:previous?.editor_size ?? settings.editor_size,editor_open_mode:previous?.editor_open_mode ?? settings.editor_open_mode,
            model_profiles,show_answer_sources:previous?.show_answer_sources ?? settings.show_answer_sources ?? true,
            notes:{...settings.notes,...previous?.notes,folder:target}})
          changed(scope)
        } catch { throw new Error('笔记已保存，但默认保存位置未保存') }
      }
      break
    }
    case 'get_settings': {
      const appearance: Partial<MemberPreferences> = view.data.preferences ?? {}
      const profiles = {...view.data.settings.model_profiles}
      for (const [model, preference] of Object.entries(appearance.model_profiles ?? {})) {
        const effort = (preference as {reasoning_effort?: unknown}).reasoning_effort
        if (effort !== undefined) {
          profiles[model] = {...(profiles[model] ?? {system_prompt:'',sag2_enabled:true,mcp_servers:[],mcp_tools:{}}),
            reasoning_effort:effort as NonNullable<Settings['model_profiles']>[string]['reasoning_effort']}
        }
      }
      value = {...view.data.settings,...appearance,model_profiles:profiles,tenant_configurable:view.data.configurable,
        reasoning_levels:view.data.reasoning_levels}
      break
    }
    case 'get_service_info':
      value = await scoped(scope, 'workspace/info')
      break
    case 'remove_all_roots':
      await scoped(scope, 'roots/remove-all', {})
      changed(scope)
      emit('data-changed')
      break
    case 'clear_all_data':
      await scoped(scope, 'data/clear', {})
      changed(scope)
      emit('data-changed')
      emit('history-changed')
      emit('settings-changed')
      break
    case 'get_access':
      value = await scoped(scope, 'settings/operation', {operation:'get_access'})
      break
    case 'save_cli_settings':
      value = await scoped(scope, 'settings/operation', {operation:'set_access',args:{access:args.access}})
      break
    case 'manage_api': {
      const action = args.action as {action:string;id?:string;name?:string;paths?:string[];
        scope?:{type:string;paths?:string[]};expires_at?:number|null}
      switch(action.action) {
        case 'status': value={enabled:true,running:true,web_enabled:true,web_running:true,host:location.hostname,
          port:Number(location.port|| (location.protocol==='https:'?443:80)),local_url:location.origin,lan_urls:[],
          key_count:0,autostart:false,last_error:null}; break
        case 'list_keys': {
          const keys = await scoped<Array<{scope:{type:string;paths:string[]}} & Record<string,unknown>>>(scope,'api/keys')
          value = keys.map(key=>({...key,scope:{...key.scope,paths:key.scope.paths.map(id=>pathFor(view,id)||'unavailable:'+id)}}))
          break
        }
        case 'create_scoped_key':
          value=await scoped(scope,'api/keys/create',{name:action.name,folders:(action.paths??[]).map(path=>folderFor(view,path).id),
            expires_at:action.expires_at??null})
          break
        case 'update_key_scope':
          if(action.scope?.type!=='folders') throw new Error('请选择至少一个文件夹')
          value=await scoped(scope,'api/keys/update',{id:action.id,folders:(action.scope.paths??[]).map(path=>folderFor(view,path).id)})
          break
        case 'revoke_key': value=await scoped(scope,'api/keys/revoke',{id:action.id}); break
        default: throw new Error('此范围不支持该操作')
      }
      break
    }
    case 'explore_overview': {
      const folder = folderFor(view,String(args.scope))
      const result = await scoped<ExploreOverview>(scope,'explore/overview',{
        scope:folder.id,query:args.query,visible:args.visible})
      value = {...result,scope:pathFor(view,result.scope),documents:result.documents.map(document=>projectedExploreDocument(view,document)),
        known_documents:result.known_documents.map(document=>projectedExploreDocument(view,document))}
      break
    }
    case 'explore_graph': {
      const folder = folderFor(view,String(args.scope))
      const result = await runJob(scope,String(args.requestId),signal=>
        scoped<ExploreGraphData>(scope,'explore/graph',{scope:folder.id},signal))
      value = {...result,scope:pathFor(view,result.scope),documents:result.documents.map(document=>projectedExploreDocument(view,document))}
      break
    }
    case 'explore_evidence': {
      const folder = folderFor(view,String(args.scope))
      const result = await scoped<ExploreEvidence>(scope,'explore/evidence',{scope:folder.id,snapshot:args.snapshot,
        source:args.source,target:args.target})
      value = {...result,left:projectedExploreDocument(view,result.left),right:projectedExploreDocument(view,result.right),
        pairs:result.pairs.map(pair=>({...pair,left:projectedCandidate(view,pair.left),right:projectedCandidate(view,pair.right)}))}
      break
    }
    case 'save_settings': {
      const settings = args.settings as Settings
      const sections = (args.sections ?? []) as string[]
      if (sections.length) {
        if (!settings.tenant_config_revision) throw new Error('当前账号没有修改租户设置的权限')
        await scoped(scope, 'settings/save', {
          revision:settings.tenant_config_revision, sections, settings,
          answer_key:args.answerKey ?? '', jev_key:args.jevKey ?? '', mineru_key:args.mineruKey ?? '',
        })
        changed(scope)
      }
      const { theme, language, editor_size, editor_open_mode, notes, show_answer_sources } = settings
      const model_profiles = Object.fromEntries(Object.entries(settings.model_profiles ?? {}).map(([model, profile]) =>
        [model, {reasoning_effort:profile.reasoning_effort}]))
      const preferences = {theme,language,editor_size,editor_open_mode,model_profiles,notes,show_answer_sources}
      try {
        await scoped(scope, 'settings/preferences', preferences)
      } catch (error) {
        if (sections.length) throw new Error('租户设置已保存，个人偏好未保存，请重新打开设置')
        throw error
      }
      changed(scope)
      break
    }
    case 'clear_model_key':
    case 'clear_mineru_key':
    case 'test_model':
    case 'list_answer_models':
    case 'test_proxy_connection':
    case 'test_mineru':
    case 'get_docling_status':
    case 'set_conversion_workers':
    case 'runtime_schema':
    case 'mineru_schema': {
      const operation = command === 'get_docling_status' ? 'docling_status' : command
      const named = Object.fromEntries(Object.entries(args).map(([key, item]) =>
        [key.replace(/[A-Z]/g, letter => '_' + letter.toLowerCase()), item]))
      value = await scoped(scope, 'settings/operation', {operation, ...(Object.keys(named).length ? {args:named} : {})})
      if (command === 'clear_model_key' || command === 'clear_mineru_key') changed(scope)
      break
    }
    case 'reindex_all':
    case 'retry_failed_indexes':
    case 'set_index_paused':
    case 'clear_index_history': {
      await scoped(scope, 'settings/operation', {operation:command,
        ...(Object.keys(args).length ? {args} : {})})
      changed(scope)
      const next = await snapshot(scope, true)
      value = command === 'set_index_paused' ? indexStatus(next) : command === 'clear_index_history' ? undefined
        : next.data.roots.flatMap(root => {
          const path = pathFor(next, root.path)
          return path ? [{...root,path}] : []
        })
      break
    }
    case 'list_roots':
      value = view.data.roots.flatMap(root => {
        const path = pathFor(view, root.path)
        return path ? [{...root,path}] : []
      })
      break
    case 'list_files':
      value = view.data.files.flatMap(file => {
        const item = view.byId.get(file.id)
        if (!file.indexed || !item) return []
        return [{ ...file.indexed, name:file.name, path:item.path, source_path:file.indexed.source_path ? item.source : undefined }]
      })
      break
    case 'list_entries': {
      const parent = key ? folderFor(view, key).id : null
      const ids = view.data.folders.filter(folder => folder.parent_id === parent).map(folder => folder.id)
        .concat(view.data.files.filter(file => file.folder_id === parent).map(file => file.id))
      value = ids.flatMap(id => view.byId.get(id)?.entry ?? []).sort((a,b) => Number(b.directory)-Number(a.directory) || a.name.localeCompare(b.name))
      break
    }
    case 'create_web_folder': {
      const parent = args.parent ? folderFor(view, String(args.parent)).id : null
      const id = await createFolder(scope, String(args.name), parent)
      value = pathFor(await snapshot(scope, true), id)
      break
    }
    case 'get_index_status': value = indexStatus(view); break
    case 'get_index_history': {
      const history = await scoped<IndexHistory[]>(scope, 'index/history')
      value = history.flatMap(record => pathFor(view, record.path) ? [{...record,path:pathFor(view,record.path)}] : [])
      break
    }
    case 'get_index_history_log': {
      const log = await scoped<{raw: string | null}>(scope, endpoint('index/log', {id:String(args.id)}))
      value = {raw:log.raw?.split('\n').filter(Boolean).map(line => {
        const record = JSON.parse(line)
        return JSON.stringify({...record,path:view.byId.get(record.path)?.source ?? ''})
      }).join('\n') ?? null}
      break
    }
    case 'search_entries':
    case 'search_quick': {
      const mode = command === 'search_entries' ? 'name' : 'quick'
      const scopeIds = (args.scope as string[]).map(path => resource(view, path))
      const result = await runJob(scope, String(args.id), signal =>
        scoped<SearchOutput>(scope, 'search', {query:args.query, mode, page:args.page, scope:scopeIds}, signal))
      value = mode === 'name' ? {...result,entries:result.hits.flatMap(hit => readable(view,hit.resource_id ?? '')?.entry ?? [])}
        : {...result,hits:result.hits.flatMap<QuickSearchHit>(hit => hit.candidate ? [{candidate:projectedCandidate(view,hit.candidate)}]
          : (readable(view,hit.resource_id ?? '') ? [{entry:readable(view,hit.resource_id!)!.entry}] : []))}
      break
    }
    case 'summarize_search':
      value = await runJob(scope, String(args.id), signal =>
        summarize(scope,view,String(args.id),String(args.question),args.results as Candidate[],signal))
      break
    case 'run_query': {
      const query = args.query as Query
      value = await runJob(scope, query.id, async signal => {
        if (query.kind === 'ask' || query.kind === 'ask_help') return ask(scope, view, query, signal)
        if (query.kind !== 'deep_search') throw new Error('此范围不支持该操作')
        const result = await scoped<SearchOutput>(scope, 'search', {
          query:query.question, mode:'deep', scope:query.scope.map(path => resource(view, path)),
        }, signal)
        return {results:result.hits.flatMap<Candidate>(hit => hit.candidate ? [projectedCandidate(view, hit.candidate)] : []),
          terms:result.terms, elapsed_ms:result.elapsed_ms, trace:[], conversation:null}
      })
      break
    }
    case 'read_help_document':
      value = await scoped<Document>(scope,endpoint('help/document',{path:key}))
      break
    case 'read_document': value = await readDocument(scope, view, key, args.expectedHash as string | undefined); break
    case 'save_document': {
      const name = key.slice(key.lastIndexOf('/')+1), expected = args.expectedHash
      const existing = view.byPath.has(key) ? fileFor(view, key) : undefined
      if (existing?.converted || existing?.indexed?.source_path) {
        if (typeof expected !== 'string' || !expected) throw new Error('资料版本已更新，请重新打开文档')
        const saved = await scoped<{id:number;name:string;body:string;hash:string}>(scope, 'file/converted', {
          file_id:existing.id, revision:existing.revision, expected_hash:expected, body:String(args.body),
        })
        changed(scope)
        value = {...saved,path:key,source_path:view.byId.get(existing.id)!.source}
        break
      }
      if (existing && existing.sha256 !== expected) {
        throw new Error('资料版本已更新，请重新打开文档')
      }
      if (expected && !existing) throw new Error('当前范围内找不到该资源')
      const folder = existing?.folder_id ?? folderFor(view, dirname(key)).id
      const saved = await upload(scope, folder, name, new Blob([String(args.body)]), undefined, existing)
      const updated = await snapshot(scope, true)
      const item = updated.byId.get(saved.id)!
      value = {id:updated.files.get(saved.id)?.indexed?.id ?? 0, path:item.path, name:saved.name,
        body:args.body, hash:updated.files.get(saved.id)?.sha256}
      break
    }
    case 'load_image': {
      if (key.startsWith('figure:')) {
        const parts = key.slice('figure:'.length).split('/')
        if (parts.length !== 3 || parts.some(part => !part)) throw new Error('图片不可用')
        const [file_id, revision, image_id] = parts
        const figure = await scoped<{data_url:string}>(scope, endpoint('figure', {file_id, revision, image_id}))
        value = figure.data_url
      } else if (key.startsWith('attachment:')) {
        const segments = key.slice('attachment:'.length).split('/'), image_id = segments.pop()!
        const photo = await scoped<{data_url:string}>(scope, endpoint('attachment', {
          image_id, ...(segments[0] ? {conversation_id:segments[0]} : {}),
        }))
        value = photo.data_url
      } else {
        const file = fileFor(view, key), signal = signalFor(scope)
        if (!view.folders.get(file.folder_id)?.can_download_original) throw new Error('当前权限无法预览原图。')
        const result = await retrieve(endpoint('file/download', {file_id:file.id, revision:String(file.revision)}), scope.session, undefined, signal)
        const mime = ({png:'image/png',jpg:'image/jpeg',jpeg:'image/jpeg',gif:'image/gif',webp:'image/webp',bmp:'image/bmp'} as Record<string,string>)[file.name.split('.').at(-1)!.toLowerCase()]
        if (!mime) throw new Error('请下载原件查看')
        const blob = await result.blob()
        signal.throwIfAborted()
        value = await new Promise<string>((resolve,reject) => {
          const reader = new FileReader()
          reader.onload = () => resolve(String(reader.result))
          reader.onerror = () => reject(reader.error)
          reader.readAsDataURL(blob.slice(0, blob.size, mime))
        })
      }
      break
    }
    case 'get_conversation':
    case 'list_conversations': {
      const chats = await scoped<Conversation[]>(scope, 'conversations')
      if(chats.some(chat=>chat.shared)&&!scope.shared.version)await loadShared(scope)
      const visible=chats.map(chat => projectedChat(view,chat))
      if(command==='get_conversation'){
        const chat=visible.find(c=>c.id===args.id)
        if(!chat)throw new Error('会话不存在或已失效')
        value=chat
      }else{
        const query=String(args.query??'').toLowerCase().trim()
        const offset=Number(args.offset??0)
        value=visible.filter(c=>(args.help==null||c.messages.some(m=>m.help===true)===args.help)
          && (!query||[c.title,...c.messages.flatMap(m=>[m.question,m.answer])].some(v=>v?.toLowerCase().includes(query))))
          .slice(offset,args.limit==null?undefined:offset+Number(args.limit))
      }
      break
    }
    case 'set_conversations_deleted': {
      if(!Array.isArray(args.ids)||typeof args.deleted!=='boolean')throw new Error('无效会话选择')
      try{
        for(const id of new Set(args.ids))await scoped(scope,'conversation/edit',{id,deleted:args.deleted})
        value=null
      }finally{emit('history-changed')}
      break
    }
    case 'clear_conversations':
      await scoped(scope,'conversations/clear',{})
      changed(scope)
      emit('history-changed')
      break
    case 'edit_conversation': value = await scoped(scope, 'conversation/edit', args); break
    case 'remove_turn': {
      const result = await scoped<{conversation:Conversation;undo:string}>(
        scope, 'conversation/edit', {id:args.id,remove_turn:args.index,updated:args.updated})
      value = { ...result, conversation:projectedChat(view,result.conversation) }
      break
    }
    case 'undo_turn': {
      const chat = await scoped<Conversation>(scope, 'conversation/undo', {undo:args.undo})
      value = projectedChat(view,chat)
      break
    }
    case 'discard_chat_images':
      value = await scoped(scope, 'attachment/discard', {ids:args.ids})
      break
    case 'list_drafts':
      value = await scoped<Draft[]>(scope, 'editor/drafts')
      break
    case 'put_draft':
    case 'delete_draft': {
      const draft = args.draft as Draft | undefined
      const path = draft?.path ?? key
      const target = view.byPath.get(path) ?? view.byPath.get(dirname(path))
      value = await scoped(scope, 'editor/draft', {path, target, draft: draft ?? null})
      break
    }
    case 'remove_indexed_file': await enterpriseFileAction(fileFor(view,key), 'remove'); break
    case 'removed_files':
      value = (await removedFiles(scope, view)).map(item => item.path)
      break
    case 'removed_entries':
      value = (await removedEntries(scope, view)).map(item => item.path)
      break
    case 'restore_removed_entry': {
      const entry = (await removedEntries(scope, view)).find(item => item.path === key)
      if (!entry) throw new Error('文件或文件夹不存在，或当前账号没有恢复权限')
      if (entry.folder) await scoped(scope, 'folder/restore', {folder_id:entry.folder.id})
      else await scoped(scope, 'file/action', {file_id:entry.file!.id, revision:entry.file!.revision, action:'restore'})
      changed(scope)
      break
    }
    case 'restore_removed_file': {
      const file = (await removedFiles(scope, view)).find(item => item.path === key)?.file
      if (!file) throw new Error('文件不存在或当前账号没有恢复权限')
      await scoped(scope, 'file/action', {file_id:file.id, revision:file.revision, action:'restore'})
      changed(scope)
      break
    }
    default: throw new Error('此范围不支持该操作')
  }
  scope.lifetime.signal.throwIfAborted()
  return value as T
}

export async function auditDownload(path: string, session: EnterpriseSession, signal: AbortSignal) {
  const { verifiedAuditCsv } = await import('./audit-csv')
  const response = await retrieve(path, session, undefined, signal)
  return verifiedAuditCsv(await response.arrayBuffer())
}

export type ResumeTicket = {job_id:string; scope_version:number}
export function resumeJob(ticket: ResumeTicket) {
  return scoped<{scope_version:number}>(current(),'jobs/resume',ticket)
}
