use anyhow::{ensure, Context, Result};
use clap::{Args, Subcommand};
use sag_core::enterprise::Control;
use std::{
    net::{IpAddr, SocketAddr},
    path::PathBuf,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Args)]
pub(super) struct Options {
    /// 企业实例专用数据目录。
    #[arg(long)]
    data_dir: PathBuf,
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// 管理本机用户的企业账号会话。
    #[command(hide = true)]
    Session {
        #[command(subcommand)]
        action: crate::enterprise_session::Action,
    },
    /// 停服备份后，将企业控制库迁移至版本 2。
    #[cfg(target_os = "linux")]
    Migrate,
    /// 停服后由唯一启用的系统管理员现场恢复口令。
    #[cfg(target_os="linux")]
    RecoverAdmin {
        #[arg(long)]
        login:String,
        #[arg(long)]
        ticket:String,
    },
    /// 停用旧程序后，以首个租户 ID 核验并接管旧实例。
    #[cfg(target_os = "linux")]
    MaintenanceAdopt {
        #[arg(long)]
        tenant_id: Uuid,
    },
    /// 开通首个账号及其租户。
    Init {
        #[arg(long)]
        login: String,
        #[arg(long)]
        tenant: String,
        #[arg(long)]
        tenant_id: Option<Uuid>,
        #[arg(long)]
        password_stdin: bool,
        /// 同时授予首账号系统管理资格。
        #[arg(long)]
        system_admin: bool,
    },
    /// 显式授予或撤销系统管理资格。
    SystemAdmin {
        #[command(subcommand)]
        action: SystemAdminAction,
    },
    /// 开通可以加入租户的账号。
    AddUser {
        #[arg(long)]
        login: String,
        #[arg(long)]
        password_stdin: bool,
    },
    /// 开通租户并指定已有账号为 Owner。
    AddTenant {
        #[arg(long)]
        tenant_id: Uuid,
        #[arg(long)]
        tenant: String,
        #[arg(long)]
        owner: String,
    },
    /// 冻结账号并吊销其会话。
    Freeze {
        #[arg(long)]
        login: String,
    },
    /// 解除账号冻结。
    Unfreeze {
        #[arg(long)]
        login: String,
    },
    /// 为暂停租户完成交接并重新启用。
    Recover {
        #[arg(long)]
        tenant_id: Uuid,
        #[arg(long)]
        owner: String,
        /// 可重复指定 目录ID=账号。
        #[arg(long, value_parser=parse_manager)]
        manager: Vec<(Uuid, String)>,
    },
    /// 配置单个租户的问答或检索模型。
    ConfigureModel {
        #[arg(long)]
        tenant_id: Uuid,
        #[arg(long,value_parser=["answer","jev"])]
        kind: String,
        #[arg(long)]
        url: String,
        #[arg(long)]
        model: String,
        #[arg(long)]
        key_stdin: bool,
    },
    /// 在企业服务停止时设置单个租户的 Excel 索引范围。
    ConfigureExcel {
        #[arg(long)]
        tenant_id: Uuid,
        #[arg(long,value_parser=["include","exclude"])]
        hidden_rows: String,
    },
    /// 企业服务停止时，安装或更新平台共享的离线文档组件。
    ImportDocling {
        /// 已解压且包含 manifest.json 的组件目录。
        #[arg(long)]
        component: PathBuf,
    },
    /// 企业服务停止时，为平台在线安装共享音视频组件。
    InstallDoclingMedia,
    /// 企业服务停止时，卸载平台共享的文档及音视频组件。
    UninstallDocling,
    /// 登记已经放入各租户资料目录且校验值匹配的原件。
    RegisterManifest {
        #[arg(long)]
        manifest: PathBuf,
        #[arg(long)]
        owner: String,
    },
    /// 启动企业 Web。
    Serve {
        #[arg(long, default_value = "127.0.0.1")]
        host: IpAddr,
        #[arg(long, default_value_t = 8367)]
        port: u16,
        /// 反向代理使用的 HTTPS 地址。
        #[arg(long)]
        origin: Option<String>,
        /// 直接提供 HTTPS 时使用的服务器证书（PEM）。
        #[arg(long, requires_all = ["tls_key", "origin"])]
        tls_cert: Option<PathBuf>,
        /// 与服务器证书匹配的私钥（PEM）。
        #[arg(long, requires = "tls_cert")]
        tls_key: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum SystemAdminAction {
    Grant { #[arg(long)] login: String },
    Revoke { #[arg(long)] login: String },
}

fn parse_manager(value: &str) -> Result<(Uuid, String), String> {
    let (folder, login) = value
        .split_once('=')
        .ok_or_else(|| "请输入目录ID=账号".to_owned())?;
    Ok((
        folder.parse::<Uuid>().map_err(|error| error.to_string())?,
        login.to_owned(),
    ))
}

fn password(stdin: bool) -> Result<String> {
    if stdin {
        let value = std::io::stdin()
            .lines()
            .next()
            .transpose()?
            .context("缺少企业口令")?;
        return Ok(value);
    }
    let (value, confirmation) = crate::enterprise_prompt::hidden(|| {
        Ok((rpassword::prompt_password("企业口令：")?, rpassword::prompt_password("确认口令：")?))
    })?;
    ensure!(
        value == confirmation,
        "两次输入的口令不一致"
    );
    Ok(value)
}

pub(super) fn run(options: &Options) -> Result<()> {
    let data = &options.data_dir;
    match &options.action {
        #[cfg(target_os = "linux")]
        Action::RecoverAdmin { login,ticket } => {
            Control::recover_admin(data,login,ticket,||password(false))?;
            println!("口令已恢复，请重新登录并复核授权");
        }
        #[cfg(target_os="linux")]
        Action::Migrate => {
            let changed = sag_core::enterprise::Maintenance::migrate(data)?;
            println!("{}", if changed { "企业控制库已迁移至版本 2 最新结构" } else { "企业控制库已是版本 2，无需迁移" });
        }
        #[cfg(target_os = "linux")]
        Action::MaintenanceAdopt { tenant_id } => {
            let operation = sag_core::enterprise::Maintenance::adopt(data, *tenant_id)?;
            println!("维护接管完成，操作 ID {operation}");
        }
        Action::Session { action } => crate::enterprise_session::run(data, action)?,
        Action::Init {
            login,
            tenant,
            tenant_id,
            password_stdin,
            system_admin,
        } => {
            let bundle = std::env::var_os("SAG_ENTERPRISE_DOCLING_BUNDLE").map(PathBuf::from);
            let id = Control::initialize_with_component(
                data, login, &password(*password_stdin)?, tenant, *tenant_id, *system_admin,
                bundle.as_deref(),
            )?;
            println!("租户已开通 {id}");
        }
        Action::SystemAdmin { action } => {
            let (login, enabled) = match action {
                SystemAdminAction::Grant { login } => (login, true),
                SystemAdminAction::Revoke { login } => (login, false),
            };
            Control::open(data)?.set_system_admin(login, enabled)?;
            println!("系统管理资格已{}", if enabled {"授予"} else {"撤销"});
        }
        Action::AddUser {
            login,
            password_stdin,
        } => {
            let id = Control::open(data)?.add_user(login, &password(*password_stdin)?)?;
            println!("账号已开通 {id}");
        }
        Action::AddTenant {
            tenant_id,
            tenant,
            owner,
        } => {
            Control::open(data)?.create_tenant(*tenant_id, tenant, owner)?;
            println!("租户已开通 {tenant_id}");
        }
        Action::Freeze { login } | Action::Unfreeze { login } => {
            let enabled = matches!(options.action, Action::Unfreeze { .. });
            let paused = Control::open(data)?.set_user_enabled(login, enabled)?;
            println!(
                "{}",
                if enabled {
                    "账号已解冻"
                } else {
                    "账号已冻结"
                }
            );
            for tenant in paused {
                println!("租户已暂停 {tenant}");
            }
        }
        Action::Recover {
            tenant_id,
            owner,
            manager,
        } => {
            Control::open(data)?.recover_tenant(*tenant_id, owner, manager)?;
            println!("租户已恢复 {tenant_id}");
        }
        Action::ConfigureModel {
            tenant_id,
            kind,
            url,
            model,
            key_stdin,
        } => {
            let value = if *key_stdin {
                std::io::stdin()
                    .lines()
                    .next()
                    .transpose()?
                    .context("缺少模型凭证")?
            } else {
                crate::enterprise_prompt::hidden(|| rpassword::prompt_password("模型凭证："))?
            };
            Control::open(data)?.configure_model(*tenant_id, kind, url, model, &value)?;
            println!("租户模型已配置");
        }
        Action::ConfigureExcel {
            tenant_id,
            hidden_rows,
        } => {
            Control::open(data)?.configure_excel(*tenant_id, hidden_rows == "include")?;
            println!("Excel 索引设置已保存，下次启动时更新对应索引");
        }
        Action::ImportDocling { component } => {
            Control::open(data)?.import_docling_component(component)?;
            println!("平台共享文档组件已安装");
        }
        Action::InstallDoclingMedia => {
            Control::open(data)?.install_docling_media()?;
            println!("平台共享音视频组件已安装");
        }
        Action::UninstallDocling => {
            Control::open(data)?.uninstall_docling_component()?;
            println!("平台共享文档及音视频组件已卸载，原件和索引保留");
        }
        Action::RegisterManifest { manifest, owner } => {
            let count = sag_core::enterprise::import_manifest(data, manifest, owner)?;
            println!("已校验并登记 {count} 份原件");
        }
        Action::Serve { host, port, origin, tls_cert, tls_key } => {
            // Cover component preparation, listener lifetime and runtime shutdown.
            #[cfg(target_os = "linux")]
            let _maintenance = sag_core::enterprise::Maintenance::shared(data)?;
            if let Some(bundle) = std::env::var_os("SAG_ENTERPRISE_DOCLING_BUNDLE") {
                Control::open(data)?.ensure_bundled_docling(&PathBuf::from(bundle))?;
            }
            if std::env::var_os("SAG_ENTERPRISE_REQUIRE_DOCLING").as_deref() == Some(std::ffi::OsStr::new("1")) {
                Control::open(data)?.require_docling_component()?;
            }
            let stop = CancellationToken::new();
            let signal = stop.clone();
            ctrlc::set_handler(move || signal.cancel())?;
            let address = SocketAddr::new(*host, *port);
            let runtime = tokio::runtime::Runtime::new()?;
            match (tls_cert, tls_key, origin) {
                (Some(cert), Some(key), Some(origin)) => runtime.block_on(
                    sag_core::http_api::serve_enterprise_tls(data.clone(), address, origin.clone(),
                        cert.clone(), key.clone(), stop),
                )?,
                (None, None, _) => runtime.block_on(sag_core::http_api::serve_enterprise(
                    data.clone(), address, origin.clone(), stop,
                ))?,
                _ => anyhow::bail!("HTTPS 需要同时指定访问地址、证书和私钥"),
            }
        }
    }
    Ok(())
}
