// Included in the enterprise web bundle. Reading and searching never uses a server.
export type HelpTopic = 'start'|'identity'|'apps'|'folders'|'sharing'|'delegation'|'api'|'faq'|'concurrency';
export type Guide = {
 id:HelpTopic;
 title:string;
 role:string;
 where:string;
 steps:[string,string][];
 result:string;
 fix:string;
};

export const zh:Guide[]=[
 {
  id:'start',title:'按角色快速入门',role:'系统管理员、部门管理员、目录管理人、员工和开发人员',where:'工作台 → 企业管理',
  steps:[
   ['系统管理员','开通张三的本地账号，登记可信的差旅填单应用。公司要使用统一登录时，在「统一身份认证」配置身份服务。'],
   ['技术部管理员','邀请张三加入技术部，等他本人确认。到「应用授权」启用填单应用，核实外部员工编号与张三的成员身份。'],
   ['财务部管理人','把《差旅报销制度》放在单独的已索引目录中。先在「目录授权」发布共享，再到「应用授权」只给技术部的填单应用开放这个目录。'],
   ['应用开发人员','在受管后端保管密钥，按员工身份发起授权。需要将报销条件写入表单时，还要申请保存派生值。'],
   ['员工张三','从填单应用打开授权申请，在技术部身份下确认财务部的制度目录。提交前核对来源和制度版本。'],
  ],
  result:'张三在技术部就能依据财务部制度填单，财务凭证目录仍然独立。',
  fix:'先查张三当前部门，再查应用开通、目录许可和员工确认。各角色的入口由当前身份决定。',
 },
 {
  id:'identity',title:'统一身份认证',role:'系统管理员配置，员工本人绑定',where:'企业管理 → 系统管理 → 统一身份认证',
  steps:[
   ['登记回调','复制页面显示的回调地址，在公司的身份服务中登记 Super-SAG 为 OIDC 客户端。这个地址用于登录，与填单应用的回调分开。'],
   ['核对身份服务','填入可识别的名称和签发者 issuer，点「自动发现」。逐一核对授权地址、令牌地址与公钥地址 JWKS，也可手工填写。网页配置要求地址与签发者同源，生产使用 HTTPS。内网地址请部署者先核准并加入 SAG_ENTERPRISE_OIDC_TRUSTED_ORIGINS。'],
   ['填写客户端','从身份服务复制客户端编号和密钥。原密钥不会显示。保留同一签发者、编号和地址时可留空沿用，改动这些信息须重新填写。'],
   ['测试再启用','点「测试连接」和「测试登录」，在新标签页完成实际登录。返回原页看到「登录测试通过」后，点「保存并生效」，输入管理员当前本地口令。改过配置要重新测试。'],
   ['张三绑定账号','先用本地口令登录并选择技术部。打开「企业管理 → 应用授权」，再次输入本地口令，点「绑定账号」并完成公司登录。以后可用「企业统一登录」。解绑会结束该账号的会话。'],
   ['停用或恢复','停用会让已绑定用户退出，保留绑定。恢复已启用的上一版前需重新测试。更换签发者、信任地址或客户端编号会清除原绑定，须通知员工重新绑定。'],
  ],
  result:'页面显示生效状态和版本。统一登录确认张三的身份，部门和目录权限仍按原授权判断。',
  fix:'登录未完成时，请核对回调域名、端口、签发者、客户端信息和浏览器弹窗权限。仍可用本地口令登录。身份服务停用员工后，请及时冻结本地账号。',
 },
 {
  id:'apps',title:'应用注册与接入',role:'系统管理员、应用开发人员、技术部管理员',where:'系统管理 → 应用管理，然后打开技术部 → 应用授权',
  steps:[
   ['注册应用','系统管理员填写「差旅填单」、用途「按公司制度填写报销单」和受信后端提供的固定 HTTPS 回调地址。回调地址不含查询串、片段或凭据。'],
   ['设置策略','保管好密钥后可在应用管理调整策略。每分钟请求上限填 0 表示不限，正整数立即生效，REST 和 MCP 共同计数。委托默认 10 分钟，可填 1–720。修改时长后待确认或未兑换的申请须重办，已签发令牌保留原到期时间。'],
   ['保管密钥','把只显示一次的密钥交给应用后端保管，避免放入浏览器、日志或聊天。丢失时轮换密钥。轮换或停用会清除既有开通关系和委托。'],
   ['开通与映射','技术部管理员启用应用，进入「员工映射与联调」，选择应用和有效成员张三，填入业务系统分配的外部员工编号并保存。先与人事记录核对，避免同名误连。'],
   ['检查联调条件','首条映射会开启强制映射，原委托失效。即使解除全部映射也不会自动降级。使用「检查 REST」或「检查 MCP」查看条件，再用真实业务后端验证员工确认、换票和撤销。'],
  ],
  result:'应用可为已核实的张三发起申请。检查只读状态，不能代替员工授权或获取正文。',
  fix:'检查失败时按提示补齐映射、应用许可及模型目标。关闭再开通部门应用后，重新核对映射和许可。',
 },
 {
  id:'folders',title:'部门目录授权',role:'部门所有者、管理员及目录管理人',where:'企业管理 → 目录授权、应用授权',
  steps:[
   ['决定谁能看','本部门资料先在「目录授权」给成员读取权限。技术部管理员在「应用授权 → 部门应用」启用填单应用。跨部门资料要先完成组织共享。'],
   ['限定资料','在来源部门打开「应用授权 → 目录应用许可」，选制度目录、接收部门技术部和填单应用。核对组织和目录编号。应用只检索所选目录直属的已索引文件，不含笔记和下级目录。'],
   ['限定用途','默认可检索名称。读取报销条件需允许读取片段，提交填单结果需允许保存派生值。转交模型另选获准的目标。只选择业务需要的项目。'],
   ['确认或撤回','点「允许授权应用使用」。本部门目录由目录管理人批准。共享目录要求同时拥有来源部门管理权和目录管理权。停用时按记录撤回许可。'],
  ],
  result:'张三可以选择一条具体许可，允许的操作会在员工确认前列明。',
  fix:'看不到目录时，确认当前部门、目录管理权、接收部门应用开通状态和共享记录。平台管理身份不会自动取得目录管理权。',
 },
 {
  id:'sharing',title:'跨部门共享',role:'财务部目录管理人和部门管理人',where:'企业管理 → 组织，然后打开目录授权 → 管理共享',
  steps:[
   ['核对组织','技术部和财务部应加入同一组织，财务部在组织中须有编辑或管理角色。网页共享可能对组织内其他部门和以后加入的部门可见，先移出无关凭证。'],
   ['发布网页共享','选择组织和制度目录，点「申请共享」。同时具备目录管理权的财务部所有者或管理员在「共享记录」核对范围，再确认发布。'],
   ['单独批准应用','在财务部「应用授权」中，为技术部的差旅填单应用批准该共享目录及所需动作。需要转交模型时，仅能选这条共享已批准的地址、模型和代理组合。'],
   ['验证与撤回','张三在技术部可以从「公司共享」查阅制度。应用仍须取得他的单次委托。要停止网页共享，请在共享记录撤回。只停应用时撤回目录应用许可。'],
  ],
  result:'制度保留在财务部。张三无需加入财务部，也不能从这条授权读取未共享的凭证。',
  fix:'网页能读但应用读不到时，核对同一条共享上的接收部门、应用和动作。重新发布或退组重入后重新授权。',
 },
 {
  id:'delegation',title:'员工委托',role:'员工张三',where:'差旅填单应用 → 打开授权申请，或企业管理 → 应用授权',
  steps:[
   ['选择身份','在可信的填单应用发起申请并打开授权链接。用自己的账号登录并选择技术部。也可把申请编号填入「确认委托申请」，点「查看申请」。'],
   ['核对内容','确认应用名称、用途、回调地址和 REST 或 MCP 接入方式。选择财务部的差旅制度目录，核对是否允许片段、保存派生值或转交指定模型。信息不符就拒绝。'],
   ['完成填单','点「同意并返回应用」。每次授权一个目录，先核对页面显示的有效期。核对填入的报销条件和来源。应用提交前还要复核制度版本和保存许可。'],
   ['结束委托','在「应用授权」找到对应应用和目录，点「撤销委托」。退出或切换部门也会使原委托失效。已经交付的数据由接收方管理。'],
  ],
  result:'填单应用只在本次授权范围内使用资料。下次申请仍由张三本人确认。',
  fix:'申请 5 分钟内有效。若找不到，请核对员工、部门、映射和申请编号。过期、撤回或许可变化后，从业务应用重新发起。',
 },
 {
  id:'api',title:'API 与 MCP',role:'受管应用后端开发人员',where:'应用后端 → 企业服务的 /v1/delegation 和 /v1/knowledge',
  steps:[
   ['核对员工','使用应用密钥作为 Bearer。已开启映射时，将已认证业务会话中的 tenant_id、external_id 交给 POST /v1/delegation/resolve，取回 member_id 和 mapping_id。'],
   ['发起授权','POST /v1/delegation/start 传入成员和部门、所需映射、一次性 state、PKCE S256 challenge 与 audience（rest 或 mcp）。让张三打开返回的 approval_url。'],
   ['后端换票','在原业务会话核对回调 state，60 秒内用应用凭据、code、verifier 和原受众请求 POST /v1/delegation/exchange。核对成员和部门，令牌只存后端。'],
   ['REST 检索','用委托令牌访问 GET /v1/me/knowledge-scopes。POST /v1/knowledge/search 传 scope_id 与 query，凭 evidence_id 调用 /v1/knowledge/evidence 读取获准片段。'],
   ['MCP 工具','已获受管模型许可时，使用 mcp 受众令牌向 /v1/mcp 初始化，再调用 knowledge_scopes、knowledge_search、knowledge_evidence、knowledge_validate。原 /mcp 和 API Key 仍限原范围。'],
   ['提交前复核','POST /v1/knowledge/validate 传 evidence_ids 和用途 purpose。读取用 read，保存派生值用 save，转交模型用 forward 并核对 target。失败即停止，结束后 POST /v1/delegation/revoke。'],
  ],
  result:'填单后端可核实报销依据和保存权限。REST 与 MCP 令牌分开使用。',
  fix:'401 检查凭证和受众，403 检查用途，404 检查范围和映射，409 重新核对版本，429 等待限额恢复。日志只留请求编号和结果。',
 },
 {
  id:'concurrency',title:'部门并发',role:'系统管理员',where:'企业管理 → 部门并发',
  steps:[
   ['查看当前并发','统计还没结束的受控请求，包括持续打开的网页事件流。10 条事件流加上 3 次正在处理的搜索，当前并发请求数就是 13。每 3 秒刷新一次。'],
   ['查看历史记录','历史峰值是同时处理过的最多请求数。新请求使部门达到生效上限时，触顶次数增加 1。部门或整个服务达到上限后被拒绝的请求另计。'],
   ['设置并发上限','找到部门，点“设置上限”。填写 1 到默认上限之间的整数，或填 0 恢复默认。保存后新请求立即按新上限判断，已有请求继续执行。'],
   ['追查异常','在平台审计中按部门 ID 和动作查询。concurrency_reached 汇总触顶，concurrency_denied 记录并发拒绝，concurrency_limit_changed 记录上限修改。']
  ],
  result:'只影响这个部门的受控请求。租户共用的应用每分钟请求上限仍然单独计算。',
  fix:'调低前先查看当前并发数。事件流也会占用并发。若新请求持续返回 429 busy，可关闭闲置页面或在管理页调高上限。'
 },
 {
  id:'faq',title:'常见问题',role:'所有角色',where:'先确认当前账号和部门，再查看对应管理页',
  steps:[
   ['公司登录成功，为何没有技术部？','统一登录不会自动加入部门。请确认本地账号绑定正确、邀请已接受、成员关系仍有效。'],
   ['为什么只有文件名？','默认目录应用许可仅供检索。请财务部检查读取片段权限。仅名称命中也没有片段依据。'],
   ['张三能在网页查，为什么填单应用查不到？','检查技术部应用启用状态和员工映射，再确认财务部针对技术部批准了同一条共享和应用，最后由张三重新确认。'],
   ['提交时报依据过期怎么办？','停止提交。核对制度是否换版、权限是否撤回或委托是否超时。重新申请并检索最新依据后再核对填单值。'],
   ['密钥丢失或人员调岗怎么办？','系统管理员轮换应用密钥，部门管理员解除旧员工映射并检查成员权限。重开后重新核实应用、许可与授权。'],
  ],
  result:'请按账号、部门、目录、应用、委托的顺序缩小问题范围。',
  fix:'仍无法处理时，向管理员提供操作时间、部门、应用、请求编号和错误码。请隐藏令牌、口令、授权码及资料正文。',
 },
];

export const en:Guide[]=[
 {
  id:'start',title:'Quick start by role',role:'Platform admins, department admins, folder managers, employees and developers',where:'Workspace → Enterprise management',
  steps:[
   ['Platform admin','Create a local account for Zhang San and register the trusted travel expense app. Configure single sign-on if the company uses it.'],
   ['Engineering admin','Invite Zhang to Engineering and wait for him to accept. Under Application access, enable the app and match his external employee ID to his membership.'],
   ['Finance manager','Index the travel reimbursement policy in its own folder. Publish the share under Folder permissions and allow the app in Engineering to use just this folder.'],
   ['Application developer','Keep the secret on a managed backend and request access for the signed-in employee. Request permission to save derived values if the form will store expense details.'],
   ['Zhang San','Open the request from the expense app. Under Engineering, review the Finance policy folder. Check the source and revision before submitting the form.'],
  ],
  result:'Zhang can use the Finance policy from Engineering while the receipts folder stays separate.',
  fix:'Check the current department, app status, folder permission and employee approval. Available controls depend on your role.',
 },
 {
  id:'identity',title:'Single sign-on',role:'A platform admin sets up the provider. Employees link their own accounts.',where:'Enterprise management → System administration → Single sign-on',
  steps:[
   ['Register the callback','Copy the callback URL exactly when registering Super-SAG as an OIDC client with your provider. The expense app uses a separate callback.'],
   ['Check provider addresses','Enter a recognizable name and the exact issuer. Select Discover endpoints and verify the authorization, token and public key (JWKS) URLs. You can also enter them manually. Use the same origin as the issuer and HTTPS in production. Ask the operator to approve private origins in SAG_ENTERPRISE_OIDC_TRUSTED_ORIGINS.'],
   ['Enter client details','Copy the client ID and secret from the provider. The stored secret stays hidden. Leave it blank to reuse it only when the issuer, ID and addresses stay the same.'],
   ['Test and enable','Select Test connection, then Test sign-in. Sign in with your provider in the new tab. Return here and wait for Sign-in verified. Choose Save and enable and enter your current local password. Retest after any change.'],
   ['Link an account','Zhang signs in locally and selects Engineering. Under Enterprise management → Application access he enters his local password again, selects Link account and signs in with the company. Next time he can use Enterprise sign-in. Unlinking ends his sessions.'],
   ['Disable or restore','Disabling signs linked users out and keeps the links. Test a previously enabled version before restoring it. Changing the issuer, trusted endpoints or client ID removes old links. Tell employees to link their accounts again.'],
  ],
  result:'Check the active status and version. Single sign-on verifies identity. Memberships and folder permissions still control access.',
  fix:'Check the callback host and port, issuer, client details and pop-up settings. Local passwords remain available. Disable the local account promptly when disabling an employee at the provider.',
 },
 {
  id:'apps',title:'Register and connect apps',role:'Platform admin, developer and Engineering admin',where:'System administration → Applications, then Engineering → Application access',
  steps:[
   ['Register the app','Enter Travel expenses, a purpose such as completing reimbursement forms, and the exact HTTPS callback URL supplied by the trusted backend. Exclude credentials, query strings and fragments.'],
   ['Protect the secret','Give the one-time secret to the backend operator. Keep it out of browsers, logs and chat. Rotate it if lost. Rotation or stopping the app clears existing department connections and grants.'],
   ['Save the policy','In Applications, set requests per minute to 0 for unlimited access. Positive limits apply immediately across REST and MCP. Grants default to 10 minutes (1–720). Changing this cancels pending requests and unused codes. Issued tokens keep their expiry.'],
   ['Enable and map','The Engineering admin enables the app. Under Employee mappings and checks, choose the app and Zhang’s active membership. Check his external employee ID against company records before saving.'],
   ['Check readiness','The first mapping makes mappings mandatory and invalidates existing grants. Removing all mappings keeps this requirement. Check REST or MCP, then verify consent, exchange and revocation from the actual backend.'],
  ],
  result:'The app can request access for Zhang. Readiness checks only report status and grant no document access.',
  fix:'Review the employee mapping, folder permission and model destination. Verify mappings and permissions again after reconnecting the app.',
 },
 {
  id:'folders',title:'Department folder permissions',role:'Department owner, admin or folder manager',where:'Enterprise management → Folder access and Application access',
  steps:[
   ['Set the audience','For local files, grant the member read access first. The Engineering admin enables the app under Department applications. For another department’s files, set up sharing first.'],
   ['Choose the source','In the source department, open Application access. Select the policy folder, Engineering and the expense app. Check the organization and folder ID. Only indexed files directly in that folder are eligible. Notes and subfolders are excluded.'],
   ['Choose the uses','Search returns names by default. Allow excerpts to read expense rules and saving derived values to submit form fields. Forwarding requires an approved model destination. Enable only what the app needs.'],
   ['Grant or withdraw','The folder manager allows the app. A shared folder also requires department management rights at the source. Withdraw the permission from the corresponding entry to stop access.'],
  ],
  result:'Zhang can select one permission and review exactly which operations it allows.',
  fix:'If a folder is missing, check the department, folder management rights, recipient app and share. Platform administration alone grants no folder access.',
 },
 {
  id:'sharing',title:'Cross-department sharing',role:'Finance folder manager and department admin',where:'Enterprise management → Organizations, then Folder access → Manage sharing',
  steps:[
   ['Check the organization','Engineering and Finance must belong to the same organization. Finance needs the editor or admin role there. Other departments, including future members, may see the web share. Move unrelated receipts out first.'],
   ['Publish a web share','Select the organization and policy folder. Request sharing. A Finance owner or admin with folder management rights reviews the scope and confirms publication.'],
   ['Approve app access','Under Application access in Finance, grant the expense app in Engineering permission to use the shared folder. Choose only model destinations approved on that same share.'],
   ['Check or withdraw','Zhang can read the policy under Company shares in Engineering. The app also needs his consent. Withdraw the share to stop web sharing, or withdraw only the app permission to stop that app.'],
  ],
  result:'The policy stays in Finance. Zhang can use it without joining Finance and cannot read unshared receipts through this grant.',
  fix:'If web access works but app access fails, check the recipient, app and allowed uses on one share. Approve again after republishing or rejoining.',
 },
 {
  id:'delegation',title:'Employee delegation',role:'Employee Zhang San',where:'Open the request from the expense app, or go to Enterprise management → Application access',
  steps:[
   ['Select your identity','Open the trusted app’s approval link, sign in as yourself and select Engineering. Alternatively, enter the request ID under Review a request and select Review.'],
   ['Review the details','Check the app, purpose, callback and audience (REST or MCP). Select the Finance policy folder. Review excerpts, saving derived values and forwarding to a named model. Decline anything unexpected.'],
   ['Complete the form','Select Approve and return. Check the lifetime shown for the selected folder. Check the expense terms and source. The app must recheck the policy revision and permission to save before submitting.'],
   ['End access','Find the app and folder under Application access and select Revoke. Signing out or switching departments also ends access. The recipient remains responsible for data already delivered.'],
  ],
  result:'The expense app can use only the approved scope. Zhang reviews each new request himself.',
  fix:'Requests last five minutes. Check your account, department, mapping and request ID. Start again from the app after expiry, withdrawal or permission changes.',
 },
 {
  id:'api',title:'API and MCP',role:'Managed application backend developer',where:'From the backend, use /v1/delegation and /v1/knowledge on the enterprise service',
  steps:[
   ['Identify the employee','Use the app secret as a Bearer credential. When mappings are required, send tenant_id and external_id from the authenticated business session to POST /v1/delegation/resolve to get member_id and mapping_id.'],
   ['Request consent','POST /v1/delegation/start with the membership, department, required mapping, unique state, PKCE S256 challenge and audience (rest or mcp). Let Zhang open the returned approval_url.'],
   ['Exchange on the backend','Verify callback state in the original business session. Within 60 seconds, send the app credential, code, verifier and original audience to POST /v1/delegation/exchange. Check the membership and department. Keep the token on the backend.'],
   ['Search with REST','Use the delegated token with GET /v1/me/knowledge-scopes. POST scope_id and query to /v1/knowledge/search. Supply evidence_id to /v1/knowledge/evidence to read approved excerpts.'],
   ['Use MCP tools','With a managed model approved, initialize /v1/mcp using an mcp token. Use knowledge_scopes, knowledge_search, knowledge_evidence and knowledge_validate. The original /mcp and API keys retain their existing limits.'],
   ['Recheck before use','POST evidence_ids and purpose to /v1/knowledge/validate. Use read for reading, save for derived values, or forward with the exact target for a model. Stop on failure. End with POST /v1/delegation/revoke.'],
  ],
  result:'The app can check the source and permission to save. Use separate tokens for REST and MCP.',
  fix:'For 401 check credentials and audience, 403 permissions, 404 scope and mapping, 409 revisions and 429 limits. Log request IDs and outcomes only.',
 },
 {
  id:'concurrency',title:'Department concurrency',role:'System administrators',where:'Enterprise management → Department concurrency',
  steps:[
   ['Check current usage','Open event streams count until closed. Ten streams and three ongoing searches count as 13 concurrent requests. The page updates every three seconds.'],
   ['Review history','The peak is the highest concurrent count observed. Reaching the department limit on admission counts as one hit. Rejections due to department or service limits are counted separately.'],
   ['Set a limit','Choose Set limit. Enter a number from 1 to the default limit or 0 to restore the default. Saving affects new requests immediately and lets existing requests finish.'],
   ['Investigate','Filter platform audit by tenant ID and action. Use concurrency_reached for grouped hits, concurrency_denied for rejections and concurrency_limit_changed for policy changes.']
  ],
  result:'Only requests from this department are affected. Per-minute application limits are independent.',
  fix:'Check current usage before lowering the limit. Close unused pages or raise the limit if new requests keep receiving 429 busy.'
 },
 {
  id:'faq',title:'Troubleshooting',role:'All roles',where:'Check your account and department before opening the relevant management page',
  steps:[
   ['Why is Engineering missing after sign-in?','Single sign-on does not join departments. Check the local account link, invitation and active membership.'],
   ['Why do I see only file names?','Ask Finance to check permission for excerpts. Matches on the file name alone have no excerpt evidence.'],
   ['Why can Zhang read the policy on the web but not in the expense app?','Check Engineering’s app status and employee mapping. Confirm that Finance approved this share for the same department and app. Ask Zhang to approve a new request.'],
   ['What if the evidence has expired?','Stop submission. Check policy revisions, withdrawal and grant expiry. Request access again and verify the form against current evidence.'],
   ['What if a secret is lost or an employee moves?','Rotate a lost app secret as a platform admin. Department admins should remove obsolete employee mappings and check membership permissions. Recheck connections and grants before resuming.'],
  ],
  result:'Work through the account, department, folder, application and employee approval in order.',
  fix:'Send your administrator the time, department, app, request ID and error code. Remove tokens, passwords, codes and document text.',
 },
];
