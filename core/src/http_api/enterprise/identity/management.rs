//! Stage a provider privately for each administrator session. Commit only the exact tested
//! config. Lock order is manager, database, pending. No lock spans an HTTP request.
use super::*;
use std::sync::MutexGuard;

pub(crate) struct Manager {
    pub(crate) base: String,
    state: Mutex<State>,
}
#[derive(Clone, Default, Deserialize, serde::Serialize)]
struct Revision {
    config: Option<Config>,
    enabled: bool,
}
#[derive(Default, Deserialize, serde::Serialize)]
struct History {
    current: Revision,
    previous: Option<Revision>,
    updated: i64,
}
struct Trial {
    provider: Arc<Provider>,
    owner: String,
    expiry: Instant,
    verified: bool,
    rollback: bool,
}
pub(super) struct State {
    version: i64,
    history: History,
    active: Option<Arc<Provider>>,
    trials: HashMap<String, Trial>,
    unreadable: bool,
}
impl Config {
    fn trust(&self) -> [&str; 5] {
        [
            &self.issuer,
            &self.authorization,
            &self.token,
            &self.jwks,
            &self.client_id,
        ]
    }
    fn public(&self) -> Value {
        json!({"name":self.name,"issuer":self.issuer,"authorization":self.authorization,"token":self.token,
          "jwks":self.jwks,"client_id":self.client_id,"client_secret":""})
    }
}
fn provider(cfg: Config, base: &str) -> Arc<Provider> {
    Arc::new(Provider {
        config: cfg,
        managed: true,
        callback: format!("{base}/enterprise/auth/oidc/callback"),
        pending: Default::default(),
    })
}
impl Manager {
    pub(crate) fn load(c: &Control, base: &str) -> Result<Self> {
        let base = base.trim_end_matches('/').to_owned();
        let stored: Option<(i64, Vec<u8>)> = c.read(|db| {
            Ok(db
                .query_row(
                    "SELECT version,cipher FROM identity_settings WHERE id=1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?)
        })?;
        let (version, history, active, unreadable) = if let Some((v, blob)) = stored {
            let decoded = storage::open(c, v, &blob)
                .and_then(|raw| Ok(serde_json::from_slice::<History>(&raw)?));
            match decoded {
                Ok(h) => {
                    let p = h
                        .current
                        .config
                        .clone()
                        .filter(|_| h.current.enabled)
                        .map(|cfg| provider(cfg, &base));
                    (v, h, p, false)
                }
                // Keep local login available, and never fall through to an old file setting.
                Err(_) => {
                    eprintln!("统一登录配置不可读，已保留本地登录。请核对实例密钥和配置。");
                    (v, History::default(), None, true)
                }
            }
        } else {
            let active = Provider::load(&base)?.map(Arc::new);
            let config = active.as_ref().map(|p| {
                let mut cfg = p.config.clone();
                if cfg.name.is_empty() {
                    cfg.name = "OIDC".into()
                }
                cfg
            });
            (
                0,
                History {
                    current: Revision {
                        config,
                        enabled: active.is_some(),
                    },
                    ..Default::default()
                },
                active,
                false,
            )
        };
        Ok(Self {
            base,
            state: Mutex::new(State {
                version,
                history,
                active,
                unreadable,
                trials: HashMap::new(),
            }),
        })
    }
    pub(super) fn lock(&self) -> Result<MutexGuard<'_, State>> {
        self.state.lock().map_err(|_| denied())
    }
    pub(crate) fn active(&self) -> Result<Option<Arc<Provider>>> {
        Ok(self.lock()?.active.clone())
    }
    pub(super) fn trial(&self, k: &str) -> Result<Arc<Provider>> {
        Ok(self
            .lock()?
            .trials
            .get(k)
            .filter(|t| t.expiry > Instant::now())
            .ok_or_else(denied)?
            .provider
            .clone())
    }
    pub(crate) fn supersede(&self, request: &Request<Incoming>) -> Result<()> {
        let s = self.lock()?;
        if let Some(p) = &s.active {
            p.supersede(request)?
        }
        for trial in s.trials.values() {
            trial.provider.supersede(request)?
        }
        Ok(())
    }
}
impl State {
    pub(super) fn ensure_current(&self, p: &Arc<Provider>, k: &str, test: bool) -> Result<()> {
        let live = if test {
            self.trials
                .get(k)
                .filter(|t| t.expiry > Instant::now())
                .map(|t| &t.provider)
        } else {
            self.active.as_ref()
        };
        if !live.is_some_and(|active| Arc::ptr_eq(active, p)) {
            return Err(control::stale());
        }
        Ok(())
    }
    pub(super) fn verify(&mut self, k: &str) -> Result<()> {
        self.trials.get_mut(k).ok_or_else(denied)?.verified = true;
        Ok(())
    }
    fn expect_version(&self, version: i64) -> Result<()> {
        if self.version != version {
            return Err(control::conflict());
        }
        Ok(())
    }
    fn preview(&self, s: &Session, base: &str) -> Value {
        let current = &self.history.current;
        let previous = self.history.previous.as_ref();
        let verified = self
            .trials
            .iter()
            .find(|(_, t)| t.owner == s.digest && t.verified && t.expiry > Instant::now())
            .map(|(ticket, _)| ticket);
        json!({"version":self.version,"updated":self.history.updated,"enabled":self.active.is_some(),
            "source":if self.version>0{"managed"}else if self.active.is_some(){"file"}else{"none"},
            "unreadable":self.unreadable,"callback":format!("{base}/enterprise/auth/oidc/callback"),
            "current":current.config.as_ref().map(Config::public),"previous":previous.and_then(|p|p.config.as_ref()).map(Config::public),
            "has_previous":previous.is_some(),"previous_enabled":previous.is_some_and(|p|p.enabled),"verified":verified})
    }
    fn candidate(&self, previous: bool, config: Option<Config>) -> Result<Config> {
        if previous {
            if config.is_some() {
                return Err(invalid());
            }
            return self
                .history
                .previous
                .as_ref()
                .filter(|p| p.enabled)
                .and_then(|p| p.config.clone())
                .ok_or_else(invalid);
        }
        let mut cfg = config.ok_or_else(invalid)?;
        if cfg.client_secret.is_empty() {
            let old = self
                .history
                .current
                .config
                .as_ref()
                .filter(|p| p.trust() == cfg.trust())
                .ok_or_else(invalid)?;
            cfg.client_secret = old.client_secret.clone();
        }
        Ok(cfg)
    }
    fn publish(&mut self, http: &Http, s: &Session, cmd: &Command, req: &str) -> Result<()> {
        self.expect_version(cmd.version)?;
        let previous = &self.history.current;
        let (next, event) = match cmd.action.as_str() {
            "disable" if previous.enabled => (
                Revision {
                    config: previous.config.clone(),
                    enabled: false,
                },
                "identity_disabled",
            ),
            "rollback" => {
                let old = self
                    .history
                    .previous
                    .clone()
                    .filter(|p| !p.enabled)
                    .ok_or_else(invalid)?;
                (old, "identity_restored")
            }
            "apply" => {
                let t = self
                    .trials
                    .get(cmd.ticket.as_deref().ok_or_else(invalid)?)
                    .filter(|t| t.owner == s.digest && t.expiry > Instant::now() && t.verified)
                    .ok_or_else(denied)?;
                (
                    Revision {
                        config: Some(t.provider.config.clone()),
                        enabled: true,
                    },
                    if t.rollback {
                        "identity_restored"
                    } else {
                        "identity_applied"
                    },
                )
            }
            _ => return Err(invalid()),
        };
        let changed = self.unreadable
            || previous.config.as_ref().map(Config::trust)
                != next.config.as_ref().map(Config::trust);
        let enabled = next.enabled;
        let active = next
            .config
            .clone()
            .filter(|_| enabled)
            .map(|cfg| provider(cfg, &http.identity.base));
        let history = History {
            current: next,
            previous: Some(previous.clone()),
            updated: now(),
        };
        let version = self.version.checked_add(1).ok_or_else(invalid)?;
        let c = &http.control;
        let cipher = storage::seal(c, version, &serde_json::to_vec(&history)?)?;
        c.write(|db|{
            admin(db,s)?;
            if db.execute("INSERT INTO identity_settings(id,version,cipher) VALUES (1,?,?)
                ON CONFLICT(id) DO UPDATE SET version=excluded.version,cipher=excluded.cipher WHERE identity_settings.version=?",
                params![version,cipher,self.version])?!=1{return Err(control::conflict())}
            // Also revoke pending grants, since a new browser session could otherwise approve them.
            if changed || !enabled {
                db.execute("DELETE FROM access_flows WHERE member IN (SELECT m.id FROM tenant_members m JOIN access_bindings b ON b.user_id=m.user_id)",[])?;
                db.execute("DELETE FROM sessions WHERE user_id IN (SELECT user_id FROM access_bindings)",[])?;
            }
            if changed{db.execute("DELETE FROM access_bindings",[])?;}
            control::user_event(db, &s.user_id, req, event)
        })?;
        self.active = active;
        self.history = history;
        self.version = version;
        self.unreadable = false;
        self.trials.clear();
        Ok(())
    }
}
pub(super) fn admin(db: &rusqlite::Connection, s: &Session) -> Result<()> {
    let a = control::auth(db, &s.digest)?;
    if !a.is_system_admin || a.user_id != s.user_id || a.scope_version != s.scope_version {
        return Err(denied());
    }
    Ok(())
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Command {
    action: String,
    version: i64,
    issuer: Option<String>,
    config: Option<Config>,
    #[serde(default)]
    previous: bool,
    ticket: Option<String>,
    password: Option<String>,
}
pub(crate) async fn manage(
    http: &Arc<Http>,
    request: Request<Incoming>,
    s: Session,
    req: &str,
    secure: bool,
) -> Result<HttpResponse> {
    let c = &http.control;
    let m = &http.identity;
    if !s.is_system_admin || secure != m.base.starts_with("https:") {
        return Err(denied());
    }
    let ok = |v| Ok(response(StatusCode::OK, v));
    if request.method() == Method::GET {
        let mut state = m.lock()?;
        c.read(|db| admin(db, &s))?;
        state.trials.retain(|_, t| t.expiry > Instant::now());
        return ok(state.preview(&s, &m.base));
    }
    if request.method() != Method::POST {
        return Err(invalid());
    }
    let cmd: Command = body(request).await?;
    m.lock()?.expect_version(cmd.version)?;
    match cmd.action.as_str() {
        "discover" => {
            let info =
                outbound::discover(cmd.issuer.as_deref().ok_or_else(invalid)?, &m.base).await?;
            c.read(|db| admin(db, &s))?;
            return ok(info);
        }
        "check" | "test" => {
            let cfg = m.lock()?.candidate(cmd.previous, cmd.config)?;
            outbound::check(&cfg, &m.base).await?;
            let mut state = m.lock()?;
            state.expect_version(cmd.version)?;
            let test = cmd.action == "test";
            c.write(|db| {
                admin(db, &s)?;
                control::user_event(
                    db,
                    &s.user_id,
                    req,
                    if test {
                        "identity_test_started"
                    } else {
                        "identity_checked"
                    },
                )
            })?;
            if test {
                state
                    .trials
                    .retain(|_, t| t.owner != s.digest && t.expiry > Instant::now());
                if state.trials.len() >= 32 {
                    return Err(denied());
                }
                let ticket = format!("probe_{}", control::token());
                let p = provider(cfg, &m.base);
                let res = p.start(c, Some(s.digest.clone()), None, secure, Some(&ticket))?;
                state.trials.insert(
                    ticket,
                    Trial {
                        owner: s.digest,
                        provider: p,
                        verified: false,
                        expiry: Instant::now() + Duration::from_secs(300),
                        rollback: cmd.previous,
                    },
                );
                return Ok(res);
            }
        }
        "apply" | "rollback" | "disable" => {
            if cmd.config.is_some() || cmd.issuer.is_some() {
                return Err(invalid());
            }
            let password = cmd.password.clone().ok_or_else(invalid)?;
            let attempt = http.passwords.begin(&s.login)?;
            let (worker, session) = (c.clone(), s.clone());
            tokio::task::spawn_blocking(move || {
                worker.reauthenticate(&session, attempt, &password)
            })
            .await??;
            m.lock()?.publish(http, &s, &cmd, req)?;
        }
        _ => return Err(invalid()),
    }
    ok(json!({"ok":true}))
}
