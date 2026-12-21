//! Per-user account sessions for the enterprise CLI.
//!
//! This is kept separate from deployment credentials and API keys. The server
//! owns tenant membership and scope; the local record contains only the
//! authenticated browser-style session and its service origin.
use anyhow::{bail, ensure, Context, Result};
use clap::Subcommand;
use reqwest::{header, Client, StatusCode, Url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::{BufRead, Write},
    net::IpAddr,
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

const COOKIE_NAME: &str = "sag_enterprise";
const MAX_RESPONSE: usize = 1024 * 1024;

#[derive(Subcommand)]
pub(super) enum Action {
    /// 登录并选择一个已加入的租户。
    Login {
        #[arg(long)]
        server: String,
        #[arg(long)]
        login: String,
        #[arg(long)]
        tenant_id: Uuid,
        #[arg(long)]
        password_stdin: bool,
    },
    /// 切换到当前账号已加入的租户。
    Select {
        #[arg(long)]
        tenant_id: Uuid,
    },
    /// 查看当前账号和租户。
    Status,
    /// 注销本机会话。
    Logout,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u8,
    origin: String,
    cookie: String,
}

#[derive(Deserialize)]
struct View {
    login: String,
    tenant_id: Option<String>,
    scope_version: i64,
    memberships: Vec<Membership>,
}

#[derive(Deserialize)]
struct Membership {
    tenant_id: String,
    name: String,
    role: String,
    state: String,
}

fn origin(value: &str) -> Result<String> {
    let url = Url::parse(value).context("企业服务地址无效")?;
    ensure!(url.username().is_empty() && url.password().is_none()
        && matches!(url.path(), "" | "/") && url.query().is_none() && url.fragment().is_none(),
        "企业服务地址只能包含协议、主机和端口");
    let host = url.host_str().context("企业服务地址缺少主机")?;
    let loopback = host.trim_matches(['[', ']']).parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
    ensure!(url.scheme() == "https" || url.scheme() == "http" && loopback,
        "企业服务需要 HTTPS；本机回环地址可使用 HTTP");
    Ok(url.origin().ascii_serialization())
}

fn valid_cookie(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn session_directory() -> Result<PathBuf> {
    let config = dirs::config_dir().context("无法获取用户配置目录")?;
    fs::create_dir_all(&config)?;
    let dir = config.join("com.supersag.enterprise-sessions");
    if !dir.exists() {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        match builder.create(&dir) {
            Ok(()) => {},
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {},
            Err(error) => return Err(error.into()),
        }
    }
    let metadata = fs::symlink_metadata(&dir)?;
    ensure!(metadata.file_type().is_dir() && !metadata.file_type().is_symlink(), "企业会话目录无效");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        ensure!(metadata.permissions().mode() & 0o077 == 0, "企业会话目录的权限过宽");
    }
    Ok(dir)
}

fn record_path(data: &Path) -> Result<PathBuf> {
    let data = data.canonicalize().context("无法打开企业实例目录")?;
    ensure!(data.join(sag_protocol::ENTERPRISE_INSTANCE_MARKER).is_file(), "请选择企业实例目录");
    let mut hash = Sha256::new();
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        hash.update(data.as_os_str().as_bytes());
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        for unit in data.as_os_str().encode_wide() { hash.update(unit.to_le_bytes()); }
    }
    #[cfg(not(any(unix, windows)))]
    hash.update(data.to_string_lossy().as_bytes());
    Ok(session_directory()?.join(format!("{:x}.json", hash.finalize())))
}

fn read(path: &Path) -> Result<Record> {
    let metadata = fs::symlink_metadata(path).context("请先登录企业账号")?;
    ensure!(metadata.file_type().is_file() && !metadata.file_type().is_symlink(), "企业会话文件无效");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        ensure!(metadata.permissions().mode() & 0o077 == 0, "企业会话文件的权限过宽");
    }
    let record: Record = serde_json::from_slice(&fs::read(path)?).context("企业会话文件无效")?;
    ensure!(record.version == 1 && valid_cookie(&record.cookie) && origin(&record.origin)? == record.origin,
        "企业会话文件无效");
    Ok(record)
}

fn save(path: &Path, record: &Record) -> Result<()> {
    let parent = path.parent().context("企业会话目录无效")?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.as_file().set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(windows)]
    {
        let username = std::env::var("USERNAME").context("无法获取当前用户")?;
        let result = sag_client::run_captured(std::process::Command::new("icacls")
            .arg(file.path()).args(["/inheritance:r", "/grant:r", &format!("{username}:F")]))?;
        ensure!(result.status.success(), "无法保护企业会话文件");
    }
    file.write_all(&serde_json::to_vec(record)?)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|error| error.error)?;
    Ok(())
}

fn client(data: &Path, timeout: Duration) -> Result<Client> {
    let mut builder = Client::builder().redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10)).timeout(timeout)
        .no_proxy();
    // The local enterprise instance may use its own LAN CA. Add only that
    // instance's public certificate; ordinary system roots remain enabled.
    let ca = data.join("tls").join("enterprise-ca.crt");
    match fs::read(&ca) {
        Ok(bytes) => {
            ensure!(bytes.len() <= 32 * 1024, "企业 CA 证书过大");
            builder = builder.add_root_certificate(
                reqwest::Certificate::from_pem(&bytes).context("企业 CA 证书无效")?
            );
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).context("无法读取企业 CA 证书"),
    }
    Ok(builder.build()?)
}

async fn response(mut response: reqwest::Response) -> Result<(StatusCode, Value)> {
    let status = response.status();
    if response.content_length().is_some_and(|size| size > MAX_RESPONSE as u64) {
        bail!("企业服务返回的数据过大");
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(bytes.len().saturating_add(chunk.len()) <= MAX_RESPONSE, "企业服务返回的数据过大");
        bytes.extend_from_slice(&chunk);
    }
    let value = serde_json::from_slice(&bytes).context("企业服务返回的数据无效")?;
    Ok((status, value))
}

fn checked(status: StatusCode, value: Value) -> Result<Value> {
    if status.is_success() { return Ok(value); }
    let message = value.get("error").and_then(|error| error.get("message"))
        .and_then(Value::as_str).unwrap_or(if status == StatusCode::UNAUTHORIZED {
            "企业会话已失效，请重新登录"
        } else { "企业请求未完成" });
    bail!("企业请求失败（{}）：{}", status.as_u16(), message)
}

async fn request(client: &Client, record: &Record, path: &str, body: Option<Value>) -> Result<(StatusCode, Value)> {
    let mut cookie = header::HeaderValue::from_str(&format!("{COOKIE_NAME}={}", record.cookie))?;
    cookie.set_sensitive(true);
    let mut request = if body.is_some() { client.post(format!("{}{path}", record.origin)) }
        else { client.get(format!("{}{path}", record.origin)) };
    request = request.header(header::ORIGIN, &record.origin).header(header::COOKIE, cookie);
    if let Some(body) = body { request = request.json(&body); }
    response(request.send().await.context("无法连接企业服务")?).await
}

async fn view(client: &Client, record: &Record) -> Result<View> {
    let (status, value) = request(client, record, "/enterprise/session", None).await?;
    Ok(serde_json::from_value(checked(status, value)?)?)
}

async fn select(client: &Client, record: &Record, tenant: Uuid) -> Result<View> {
    let current = view(client, record).await?;
    let (status, value) = request(client, record, "/enterprise/switch", Some(json!({
        "tenant_id":tenant, "scope_version":current.scope_version,
    }))).await?;
    Ok(serde_json::from_value(checked(status, value)?)?)
}

fn show(view: &View) {
    println!("账号：{}", view.login);
    if let Some(member) = view.memberships.iter().find(|member|
        view.tenant_id.as_deref() == Some(&member.tenant_id) && member.state == "active") {
        println!("当前租户：{}（{}，{}）", member.name, member.tenant_id, member.role);
    } else {
        println!("尚未选择租户");
    }
}

fn password(stdin: bool) -> Result<String> {
    if stdin {
        return std::io::stdin().lock().lines().next().transpose()?.context("缺少企业口令");
    }
    Ok(crate::enterprise_prompt::hidden(|| rpassword::prompt_password("企业口令："))?)
}

pub(super) fn run(data: &Path, action: &Action) -> Result<()> {
    let path = record_path(data)?;
    // Serialize account changes from this OS user so a concurrent login cannot
    // discard an otherwise valid session without revoking it on the server.
    let lock = OpenOptions::new().read(true).write(true).create(true).truncate(false)
        .open(path.with_extension("lock"))?;
    lock.lock().context("无法锁定企业会话")?;
    tokio::runtime::Runtime::new()?.block_on(async {
        let client = client(data, Duration::from_secs(30))?;
        match action {
            Action::Login { server, login, tenant_id, password_stdin } => {
                let origin = origin(server)?;
                let previous = match path.symlink_metadata() {
                    Ok(_) => Some(read(&path)?),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                    Err(error) => return Err(error.into()),
                };
                let reply = client.post(format!("{origin}/enterprise/login"))
                    .header(header::ORIGIN, &origin)
                    .json(&json!({"login":login,"password":password(*password_stdin)?}))
                    .send().await.context("无法连接企业服务")?;
                let retry_after = reply.headers().get(header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok())
                    .filter(|s| *s > 0);
                let cookie = reply.headers().get_all(header::SET_COOKIE).iter()
                    .filter_map(|value| value.to_str().ok())
                    .filter_map(|value| value.split(';').next()?.split_once('='))
                    .find(|(name, value)| *name == COOKIE_NAME && valid_cookie(value))
                    .map(|(_, value)| value.to_owned());
                let (status, value) = response(reply).await?;
                if status == StatusCode::TOO_MANY_REQUESTS {
                    match (value.pointer("/error/code").and_then(Value::as_str), retry_after) {
                        (Some("account_cooldown"), Some(s)) => bail!("企业登录（429 account_cooldown）：此账号暂时无法验证口令，请在 {s} 秒后重试。"),
                        (Some("busy"), Some(s)) => bail!("企业登录（429 busy）：服务繁忙，请在 {s} 秒后重试。"),
                        _ => {}
                    }
                }
                checked(status, value)?;
                let record = Record { version:1, origin, cookie:cookie.context("企业服务没有返回会话")? };
                let result = async {
                    let selected = select(&client, &record, *tenant_id).await?;
                    if let Some(previous) = previous {
                        let (status, value) = request(&client, &previous, "/enterprise/logout", Some(json!({}))).await?;
                        if status != StatusCode::UNAUTHORIZED { checked(status, value)?; }
                    }
                    save(&path, &record)?;
                    Ok::<_, anyhow::Error>(selected)
                }.await;
                match result {
                    Ok(selected) => show(&selected),
                    Err(error) => {
                        let _ = request(&client, &record, "/enterprise/logout", Some(json!({}))).await;
                        return Err(error);
                    }
                }
            }
            Action::Select { tenant_id } => show(&select(&client, &read(&path)?, *tenant_id).await?),
            Action::Status => show(&view(&client, &read(&path)?).await?),
            Action::Logout => {
                let record = read(&path)?;
                let (status, value) = request(&client, &record, "/enterprise/logout", Some(json!({}))).await?;
                if status != StatusCode::UNAUTHORIZED { checked(status, value)?; }
                fs::remove_file(&path)?;
                println!("企业会话已退出");
            }
        }
        Ok(())
    })
}

pub(super) async fn execute(
    data: &Path, path: PathBuf, command: sag_protocol::Command, timeout: u64,
) -> Result<sag_protocol::Response> {
    let record = read(&record_path(data)?)?;
    let client = client(data, Duration::from_secs(timeout.saturating_add(5)))?;
    let session = view(&client, &record).await?;
    let tenant = session.tenant_id.context("请先选择企业租户")?;
    let mut cookie = header::HeaderValue::from_str(&format!("{COOKIE_NAME}={}", record.cookie))?;
    cookie.set_sensitive(true);
    let reply = client.post(format!("{}/enterprise/cli/execute", record.origin))
        .header(header::ORIGIN, &record.origin).header(header::COOKIE, cookie)
        .header("X-Sag-Tenant", tenant).header("X-Sag-Scope", session.scope_version)
        .json(&json!({"path":path,"command":command,"timeout":timeout}))
        .send().await.context("无法连接企业服务")?;
    let (status, value) = response(reply).await?;
    Ok(serde_json::from_value(checked(status, value)?)?)
}
