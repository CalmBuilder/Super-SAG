//! Operator configuration and live, versioned enterprise OIDC. Login never provisions an account.
use super::*;
use control::{
    delegation::{challenge, valid_url},
    denied, invalid, now, unauthenticated,
};
use jsonwebtoken::{decode, decode_header, jwk::JwkSet, Algorithm, DecodingKey, Validation};
use reqwest::Url;
use rusqlite::{params, OptionalExtension};

mod management;
mod outbound;
mod storage;
pub(super) use management::{manage, Manager};

#[derive(Deserialize, serde::Serialize, Clone)]
#[serde(deny_unknown_fields)]
struct Config {
    #[serde(default)]
    name: String,
    issuer: String,
    authorization: String,
    token: String,
    jwks: String,
    client_id: String,
    client_secret: String,
}
pub(super) struct Provider {
    config: Config,
    managed: bool,
    callback: String,
    pending: Mutex<HashMap<String, Pending>>,
}
#[derive(Clone)]
struct Pending {
    in_flight: bool,
    expires: Instant,
    nonce: String,
    verifier: String,
    browser: String,
    old: Option<Session>,
    bind: Option<Session>,
    bindings: Arc<HashMap<String, String>>,
}

// Pin only the subject that eventually authenticates. Unrelated account
// changes must not invalidate a sign-in or let a new binding redeem an old flow.
fn bindings(db: &rusqlite::Connection, issuer: &str) -> Result<HashMap<String, String>> {
    let mut q = db.prepare("SELECT b.subject,b.binding_id,u.session_version FROM users u JOIN access_bindings b ON b.user_id=u.id WHERE
        u.enabled=1 AND b.issuer=?")?;
    let result = q
        .query_map([issuer], |r| {
            Ok((
                r.get::<_, String>(0)?,
                format!("{}:{}", r.get::<_, String>(1)?, r.get::<_, i64>(2)?),
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(result)
}
fn browser_id(request: &Request<Incoming>) -> Option<String> {
    let mut cookies = request
        .headers()
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|h| h.to_str().ok())
        .flat_map(|s| s.split(';'))
        .filter_map(|x| x.trim().strip_prefix("sag_login="));
    let value = cookies.next()?;
    if cookies.next().is_some() {
        return None;
    }
    Some(control::digest(value))
}

impl Provider {
    pub(super) fn display_name(&self) -> &str {
        &self.config.name
    }

    // Clearing a cookie cannot stop a callback that already left the browser.
    // Supersede it on the server, including while the provider is responding.
    pub(super) fn supersede(&self, request: &Request<Incoming>) -> Result<()> {
        if let Some(browser) = browser_id(request) {
            self.pending
                .lock()
                .map_err(|_| denied())?
                .retain(|_, t| t.browser != browser)
        }
        Ok(())
    }
    pub(super) fn load(base: &str) -> Result<Option<Self>> {
        let Some(path) = std::env::var_os("SAG_ENTERPRISE_OIDC_CONFIG") else {
            return Ok(None);
        };
        let meta = std::fs::symlink_metadata(&path)?;
        ensure!(meta.is_file() && meta.len() < 65536, "OIDC 配置文件异常");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            ensure!(
                meta.permissions().mode() & 0o077 == 0,
                "OIDC 配置文件仅允许所有者访问"
            );
        }
        let config: Config =
            serde_json::from_slice(&std::fs::read(path)?).map_err(|_| invalid())?;
        for url in [&config.authorization, &config.token, &config.jwks] {
            let u = valid_url(url)?;
            ensure!(
                !base.starts_with("https:") || u.scheme() == "https",
                "身份服务须为 HTTPS"
            );
        }
        let issuer = valid_url(&format!("{}/", config.issuer.trim_end_matches('/')))?;
        ensure!(
            !base.starts_with("https:") || issuer.scheme() == "https",
            "签发者须使用 HTTPS"
        );
        ensure!(
            !config.client_id.is_empty() && !config.client_secret.is_empty(),
            "OIDC 凭证未配置"
        );
        let callback = format!(
            "{}/enterprise/auth/oidc/callback",
            base.trim_end_matches('/')
        );
        valid_url(&callback)?;
        Ok(Some(Self {
            config,
            managed: false,
            callback,
            pending: Default::default(),
        }))
    }
    fn start(
        &self,
        c: &Control,
        old: Option<String>,
        bind: Option<Session>,
        secure: bool,
        test: Option<&str>,
    ) -> Result<HttpResponse> {
        let browser = control::token();
        let state = test.map(str::to_owned).unwrap_or_else(control::token);
        {
            let mut pending = self.pending.lock().map_err(|_| denied())?;
            pending.retain(|_, x| x.expires > Instant::now());
            if pending.len() >= 512 {
                return Err(denied());
            }
        }
        let (old, bindings) = c.read(|db| {
            let session = old.as_deref().and_then(|d| control::auth(db, d).ok());
            let known = if bind.is_none() && test.is_none() {
                bindings(db, &self.config.issuer)?
            } else {
                HashMap::new()
            };
            Ok((session, known))
        })?;
        // Concurrent logins against the same directory share an immutable snapshot.
        let bindings = self
            .pending
            .lock()
            .map_err(|_| denied())?
            .values()
            .find(|x| *x.bindings == bindings)
            .map(|x| Arc::clone(&x.bindings))
            .unwrap_or_else(|| Arc::new(bindings));
        let txn = Pending {
            in_flight: false,
            expires: Instant::now() + Duration::from_secs(300),
            nonce: control::token(),
            verifier: control::token(),
            browser: control::digest(&browser),
            old,
            bind,
            bindings,
        };
        let mut url = valid_url(&self.config.authorization)?;
        url.query_pairs_mut()
            .append_pair("client_id", &self.config.client_id)
            .append_pair("redirect_uri", &self.callback)
            .append_pair("response_type", "code")
            .append_pair("scope", "openid")
            .append_pair("state", &state)
            .append_pair("nonce", &txn.nonce)
            .append_pair("code_challenge", &challenge(&txn.verifier))
            .append_pair("code_challenge_method", "S256");
        let mut result = if let Some(ticket) = test {
            response(
                StatusCode::OK,
                json!({"redirect":url.as_str(),"ticket":ticket}),
            )
        } else if txn.bind.is_some() {
            response(StatusCode::OK, json!({"redirect":url.as_str()}))
        } else {
            redirect(url.as_str())?
        };
        let mut pending = self.pending.lock().map_err(|_| denied())?;
        pending.retain(|_, x| x.expires > Instant::now());
        if pending.len() >= 512 {
            return Err(denied());
        }
        pending.insert(state, txn);
        result
            .headers_mut()
            .append(header::SET_COOKIE, transaction_cookie(&browser, secure)?);
        Ok(result)
    }
    async fn validate(&self, txn: &Pending, code: &str) -> Result<String> {
        let cfg = &self.config;
        let client = outbound::client(&cfg.token, self.managed, &self.callback).await?;
        let form = urlencoded(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("code_verifier", &txn.verifier),
            ("client_id", &cfg.client_id),
            ("client_secret", &cfg.client_secret),
            ("redirect_uri", &self.callback),
        ]);
        let r = limited_json(
            client
                .post(&cfg.token)
                .header("content-type", "application/x-www-form-urlencoded")
                .body(form),
        )
        .await?;
        let jwt = r["id_token"].as_str().ok_or_else(denied)?;
        let header = decode_header(jwt)?;
        let kid = header.kid.ok_or_else(denied)?;
        if header.alg != Algorithm::RS256 || kid.is_empty() {
            return Err(denied());
        }
        let keys = limited_json(
            outbound::client(&cfg.jwks, self.managed, &self.callback)
                .await?
                .get(&cfg.jwks),
        )
        .await?;
        let mut matches = keys["keys"]
            .as_array()
            .ok_or_else(denied)?
            .iter()
            .filter(|j| j["kid"] == kid);
        let key = matches.next().ok_or_else(denied)?;
        if matches.next().is_some()
            || key["kty"] != "RSA"
            || (key.get("key_ops").is_some_and(|ops| {
                !ops.as_array()
                    .is_some_and(|v| v.iter().any(|op| op == "verify"))
            }))
            || (!key["use"].is_null() && key["use"] != "sig")
            || (!key["alg"].is_null() && key["alg"] != "RS256")
        {
            return Err(denied());
        }
        let jwks: JwkSet = serde_json::from_value(json!({"keys":[key]}))?;
        let mut v = Validation::new(Algorithm::RS256);
        v.leeway = 30;
        v.validate_nbf = true;
        v.set_issuer(&[&cfg.issuer]);
        v.set_audience(&[&cfg.client_id]);
        v.set_required_spec_claims(&["iss", "aud", "exp", "sub"]);
        let claims = decode::<Value>(jwt, &DecodingKey::from_jwk(&jwks.keys[0])?, &v)?.claims;
        let subject = claims["sub"].as_str().ok_or_else(denied)?;
        let iat = claims["iat"].as_i64().ok_or_else(denied)?;
        if claims["nonce"] != txn.nonce
            || claims["iss"] != cfg.issuer
            || subject.trim().is_empty()
            || subject.len() > 255
            || !(now() - 330..=now() + 30).contains(&iat)
            || claims["exp"].as_i64().is_none_or(|exp| exp < iat)
            || (claims["aud"] != cfg.client_id && claims["aud"] != json!([cfg.client_id]))
            || claims.get("azp").is_some_and(|azp| azp != &cfg.client_id)
        {
            return Err(denied());
        }
        Ok(subject.into())
    }
}
fn urlencoded(pairs: &[(&str, &str)]) -> String {
    let mut u = Url::parse("http://localhost/").unwrap();
    u.query_pairs_mut().extend_pairs(pairs);
    u.query().unwrap().into()
}
async fn limited_json(b: reqwest::RequestBuilder) -> Result<Value> {
    let mut r = b.send().await?;
    if r.status() != StatusCode::OK {
        return Err(denied());
    }
    let mut buf = Vec::new();
    while let Some(bytes) = r.chunk().await? {
        if buf.len() + bytes.len() > 131072 {
            return Err(denied());
        }
        buf.extend_from_slice(&bytes)
    }
    Ok(serde_json::from_slice(&buf)?)
}
fn redirect(to: &str) -> Result<HttpResponse> {
    let mut res = response(StatusCode::SEE_OTHER, Value::Null);
    res.headers_mut().insert(header::LOCATION, to.parse()?);
    res.headers_mut()
        .insert("referrer-policy", "no-referrer".parse()?);
    Ok(res)
}
pub(super) fn transaction_cookie(value: &str, secure: bool) -> Result<hyper::http::HeaderValue> {
    Ok(format!(
        "sag_login={value}; Path=/enterprise/; HttpOnly; SameSite=Lax; Max-Age={}{}",
        if value.is_empty() { 0 } else { 300 },
        if secure { "; Secure" } else { "" }
    )
    .parse()?)
}
pub(super) async fn handle(
    http: &Arc<Http>,
    request: Request<Incoming>,
    req: &str,
    secure: bool,
) -> Result<HttpResponse> {
    let c = &http.control;
    let active = http.identity.active()?;
    let provider = || active.as_ref().ok_or_else(control::missing);
    if http.identity.base.starts_with("https:") != secure {
        return Err(denied());
    }
    let old = cookie(&request).map(control::digest);
    match (request.method(), request.uri().path()) {
        (&Method::GET, "/enterprise/auth/oidc/login") => {
            provider()?.start(c, old, None, secure, None)
        }
        (&Method::GET, "/enterprise/auth/oidc/callback") => {
            let u = Url::parse(&format!(
                "http://localhost/?{}",
                request.uri().query().unwrap_or_default()
            ))?;
            let mut fields = HashMap::new();
            for (k, v) in u.query_pairs() {
                if fields.insert(k.into_owned(), v.into_owned()).is_some() {
                    return Err(invalid());
                }
            }
            let state = fields.get("state").ok_or_else(invalid)?;
            let test = state.starts_with("probe_");
            let p = if test {
                http.identity.trial(state)?
            } else {
                provider()?.clone()
            };
            if fields.contains_key("error")
                || fields.get("iss").is_some_and(|i| i != &p.config.issuer)
            {
                return Err(denied());
            }
            let code = fields.get("code").ok_or_else(invalid)?;
            let browser = browser_id(&request).ok_or_else(denied)?;
            let txn = {
                let mut map = p.pending.lock().map_err(|_| denied())?;
                let txn = map.get_mut(state).ok_or_else(denied)?;
                if txn.browser != browser || txn.in_flight || txn.expires <= Instant::now() {
                    return Err(denied());
                }
                txn.in_flight = true;
                txn.clone()
            };
            let subject = p.validate(&txn, code).await.map_err(|_| unauthenticated());
            if subject.is_err() {
                p.pending.lock().map_err(|_| denied())?.remove(state);
            }
            let subject = subject?;
            // Never issue a session using a provider superseded while the IdP was answering.
            let mut current = http.identity.lock()?;
            current.ensure_current(&p, state, test)?;
            let key = control::token();
            c.write(|db| {
                if p.pending.lock().map_err(|_|denied())?.remove(state).is_none(){return Err(control::stale())}
                if txn.expires <= Instant::now() {
                    return Err(control::stale());
                }
                if let Some(ref initial) = txn.old {
                    let current = control::auth(db, &initial.digest)?;
                    if current.scope_version != initial.scope_version
                        || current.user_id != initial.user_id
                    {
                        return Err(control::stale());
                    }
                }
                // A Strict session cookie may be absent on the cross-site redirect.
                if old.as_ref().is_some_and(|d| {
                    control::auth(db, d).is_ok() && txn.old.as_ref().map(|s| &s.digest) != Some(d)
                }) {
                    return Err(denied());
                }
                if test {
                    let admin = txn.old.as_ref().filter(|s|s.is_system_admin).ok_or_else(denied)?;
                    management::admin(db, admin)?;
                    return control::user_event(db, &admin.user_id, req, "identity_tested");
                }
                if txn.bind.is_none() {
                    let expected = txn.bindings.get(&subject).ok_or_else(unauthenticated)?;
                    if !db
                        .prepare("SELECT 1 FROM access_bindings b JOIN users u ON u.id=b.user_id WHERE b.issuer=? AND b.subject=? AND
                            u.enabled=1 AND b.binding_id||':'||u.session_version=?")?
                        .exists(params![p.config.issuer, subject, expected])?
                    {
                        return Err(unauthenticated());
                    }
                }
                if let Some(s) = txn.bind {
                    let check = control::auth(db, &s.digest)?;
                    if check.scope_version != s.scope_version {
                        return Err(denied());
                    }
                    if db.execute(
                        "INSERT OR IGNORE INTO access_bindings VALUES(?,?,?,?)",
                        params![p.config.issuer, subject, s.user_id, control::id()],
                    )? != 1
                    {
                        return Err(control::conflict());
                    }
                    control::user_event(db, &s.user_id, req, "oidc_bound")?;
                }
                let user: String = db
                    .query_row("SELECT b.user_id FROM access_bindings b JOIN users u ON u.id=b.user_id AND u.enabled=1 WHERE b.issuer=? AND
                        b.subject=?", params![p.config.issuer, subject], |r| r.get(0))
                    .optional()?
                    .ok_or_else(unauthenticated)?;
                if let Some(d) = txn.old {
                    db.execute("DELETE FROM sessions WHERE digest=?", [d.digest])?;
                }
                db.execute(
                    "INSERT INTO sessions(digest,user_id,user_version,expires_at) SELECT ?,id,session_version,? FROM users WHERE
                        id=?",
                    params![
                        control::digest(&key),
                        now() + i64::from(http.session_seconds),
                        user
                    ],
                )?;
                control::user_event(db, &user, req, "oidc_login")
            })?;
            if test {
                current.verify(state)?;
                let mut res = response(StatusCode::OK, json!("登录测试通过。请返回原标签页保存。 Sign-in verified. Return to the original tab to save."));
                res.headers_mut()
                    .insert("referrer-policy", "no-referrer".parse()?);
                res.headers_mut()
                    .append(header::SET_COOKIE, transaction_cookie("", secure)?);
                return Ok(res);
            }
            let mut res = redirect("/")?;
            set_cookie(&mut res, &key, secure, http.session_seconds);

            Ok(res)
        }
        (&Method::POST, "/enterprise/auth/oidc/bind")
        | (&Method::POST, "/enterprise/auth/oidc/unbind") => {
            let bind = request.uri().path().ends_with("/bind");
            let session = c.session(cookie(&request).ok_or_else(unauthenticated)?)?;
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Verify {
                password: String,
            }
            let input: Verify = body(request).await?;
            let attempt = http.passwords.begin(&session.login)?;
            let who = session.clone();
            let worker = c.clone();
            tokio::task::spawn_blocking(move || {
                worker.reauthenticate(&who, attempt, &input.password)
            })
            .await??;
            if bind {
                return provider()?.start(c, old, Some(session), secure, None);
            }
            c.write(|db| {
                control::auth(db, &session.digest)?;
                db.execute(
                    "DELETE FROM access_bindings WHERE user_id=?",
                    [&session.user_id],
                )?;
                db.execute("DELETE FROM sessions WHERE user_id=?", [&session.user_id])?;
                control::user_event(db, &session.user_id, req, "oidc_unbound")
            })?;
            let mut res = response(StatusCode::OK, json!({"redirect":"/"}));
            set_cookie(&mut res, "", secure, 0);
            Ok(res)
        }
        _ => Err(control::missing()),
    }
}
