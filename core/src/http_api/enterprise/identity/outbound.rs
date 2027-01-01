//! Identity-center requests never inherit a proxy, a redirect or a second DNS resolution.
use super::*;
use std::net::{Ipv4Addr, Ipv6Addr};

fn public4(a: Ipv4Addr) -> bool {
    let [x, y, z, _] = a.octets();
    !a.is_private()
        && !a.is_link_local()
        && !a.is_documentation()
        && x != 0
        && x != 127
        && x < 224
        && !(x == 100 && (64..=127).contains(&y))
        && !(x == 198 && (y == 18 || y == 19))
        && !(x == 192 && ((y == 0 && z == 0) || (y == 88 && z == 99)))
}
fn public6(a: Ipv6Addr) -> bool {
    let [hi, lo, ..] = a.segments();
    (0x2000..0x4000).contains(&hi)
        && !(hi == 0x2001 && (lo < 0x200 || lo == 0xdb8))
        && hi != 0x2002
        && !(hi == 0x3fff && lo < 0x1000)
}
fn allowed(url: &Url, ip: IpAddr, dev: bool) -> bool {
    if dev {
        return ip.is_loopback()
            && url.scheme() == "http"
            && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    }
    if url.scheme() != "https" {
        return false;
    }
    let extra = std::env::var("SAG_ENTERPRISE_OIDC_TRUSTED_ORIGINS")
        .unwrap_or_default()
        .split(',')
        .any(|s| s.trim() == url.origin().ascii_serialization());
    match ip {
        IpAddr::V4(a) => public4(a) || (extra && a.is_private()),
        IpAddr::V6(a) => public6(a) || (extra && a.is_unique_local()),
    }
}
pub(super) async fn client(endpoint: &str, managed: bool, base: &str) -> Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(8));
    // Legacy file endpoints are fixed by the operator; do not extend that trust to form values.
    if managed {
        let url = valid_url(endpoint)?;
        let host = url.host_str().ok_or_else(invalid)?.trim_matches(['[', ']']);
        let port = url.port_or_known_default().ok_or_else(invalid)?;
        let addresses: Vec<_> = tokio::time::timeout(
            Duration::from_secs(4),
            tokio::net::lookup_host((host, port)),
        )
        .await
        .map_err(|_| denied())?
        .map_err(|_| denied())?
        .collect();
        if addresses.is_empty()
            || !addresses
                .iter()
                .all(|a| allowed(&url, a.ip(), base.starts_with("http:")))
        {
            return Err(denied());
        }
        builder = builder.resolve_to_addrs(host, &addresses);
    }
    Ok(builder.build()?)
}
pub(super) fn issuer(s: &str) -> Result<Url> {
    if s.len() > 2048 || s.ends_with("//") {
        return Err(invalid());
    }
    valid_url(&format!("{}/", s.trim_end_matches('/')))
}
fn endpoints(origin: &Url, values: [&str; 3]) -> Result<()> {
    for raw in values {
        if valid_url(raw)?.origin() != origin.origin() {
            return Err(denied());
        }
    }
    Ok(())
}
pub(super) async fn discover(raw: &str, base: &str) -> Result<Value> {
    let origin = issuer(raw)?;
    let address = format!("{}.well-known/openid-configuration", origin.as_str());
    let info = limited_json(client(&address, true, base).await?.get(&address))
        .await
        .map_err(|_| invalid())?;
    if info["issuer"] != raw {
        return Err(invalid());
    }
    for (field, required) in [
        ("response_types_supported", "code"),
        ("id_token_signing_alg_values_supported", "RS256"),
        ("code_challenge_methods_supported", "S256"),
        (
            "token_endpoint_auth_methods_supported",
            "client_secret_post",
        ),
    ] {
        if let Some(list) = info.get(field) {
            if !list
                .as_array()
                .is_some_and(|values| values.iter().any(|v| v == required))
            {
                return Err(invalid());
            }
        }
    }
    let field = |k: &str| info[k].as_str().ok_or_else(invalid);
    let (auth, token, jwks) = (
        field("authorization_endpoint")?,
        field("token_endpoint")?,
        field("jwks_uri")?,
    );
    endpoints(&origin, [auth, token, jwks])?;
    Ok(json!({"authorization":auth,"token":token,"jwks":jwks}))
}
pub(super) async fn check(cfg: &Config, base: &str) -> Result<()> {
    endpoints(
        &issuer(&cfg.issuer)?,
        [&cfg.authorization, &cfg.token, &cfg.jwks],
    )?;
    if cfg.name.trim().is_empty()
        || cfg.name.chars().count() > 100
        || cfg.client_id.trim().is_empty()
        || cfg.client_id.len() > 256
        || cfg.client_secret.is_empty()
        || cfg.client_secret.len() > 4096
        || [&cfg.name, &cfg.client_id, &cfg.client_secret]
            .iter()
            .any(|s| s.chars().any(char::is_control))
    {
        return Err(invalid());
    }
    let client = client(&cfg.jwks, true, base).await?;
    let value = limited_json(client.get(&cfg.jwks))
        .await
        .map_err(|_| invalid())?;
    let set: JwkSet = serde_json::from_value(value).map_err(|_| invalid())?;
    let mut kids = std::collections::HashSet::new();
    let mut usable = false;
    for key in &set.keys {
        if let Some(kid) = key.common.key_id.as_deref().filter(|k| !k.is_empty()) {
            if !kids.insert(kid) {
                return Err(invalid());
            }
            let j = serde_json::to_value(key)?;
            if j["kty"] == "RSA"
                && (j["alg"].is_null() || j["alg"] == "RS256")
                && (j["use"].is_null() || j["use"] == "sig")
                && (j["key_ops"].is_null()
                    || j["key_ops"]
                        .as_array()
                        .is_some_and(|ops| ops.iter().any(|op| op == "verify")))
                && DecodingKey::from_jwk(key).is_ok()
            {
                usable = true
            }
        }
    }
    if !usable {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn enterprise_identity_address_policy() {
        let u = Url::parse("https://id.example.invalid/keys").unwrap();
        for s in [
            "127.0.0.1",
            "0.0.0.0",
            "100.64.0.0",
            "100.127.255.255",
            "192.0.2.255",
            "169.254.169.254",
            "224.0.0.1",
            "::1",
            "::ffff:127.0.0.1",
            "2002::1",
            "64:ff9b::1",
            "fe80::1",
        ] {
            assert!(!allowed(&u, s.parse().unwrap(), false), "{s}");
        }
        assert!(allowed(&u, "8.8.8.8".parse().unwrap(), false));
        assert!(endpoints(&u, [u.as_str(), u.as_str(), "https://other.invalid/key"]).is_err());
    }
}
