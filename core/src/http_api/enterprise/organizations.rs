use super::*;
use control::organizations::{Change, Query, Role};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Create {
    operation_id: Uuid,
    name: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Approval {
    version: i64,
    require_approval: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Version {
    version: i64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Preview {
    invite_code: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Join {
    organization_id: Uuid,
    invite_code: String,
    version: i64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Apply {
    organization_id: Uuid,
    invite_code: String,
    version: i64,
    #[serde(default)]
    role: Role,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Review {
    version: i64,
    approved: bool,
    #[serde(default, deserialize_with = "explicit_role")]
    role: Option<Role>,
}
fn explicit_role<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Role>, D::Error> {
    Role::deserialize(d).map(Some)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetRole {
    version: i64,
    role: Role,
}

fn key(raw: &str) -> Result<String> {
    Uuid::parse_str(raw)
        .map(|id| id.to_string())
        .map_err(|_| control::invalid())
}

pub(super) async fn route(
    control: &Control,
    caller: &Scope,
    request: Request<Incoming>,
    id: &str,
) -> Result<Value> {
    let path = request.uri().path().to_owned();
    let parts: Vec<_> = path.split('/').skip(3).collect();
    if request.uri().query().is_some() && request.method() != Method::DELETE {
        return Err(control::invalid());
    }
    let get = |q| control.organization_query(caller, q);
    let change =
        |oid: String, version, op| control.organization_change(caller, &oid, version, op, id);
    match (request.method().clone(), parts.as_slice()) {
        (Method::GET, []) => get(Query::List),
        (Method::GET, [oid]) => get(Query::Detail(key(oid)?)),
        (Method::GET, [oid, "members"]) => get(Query::Members(key(oid)?)),
        (Method::GET, [oid, "join-requests"]) => get(Query::Pending(key(oid)?)),
        (Method::POST, []) => {
            let v: Create = body(request).await?;
            control.organization_create(caller, &v.operation_id.to_string(), &v.name, id)
        }
        (Method::PUT, [oid]) => {
            let v: Approval = body(request).await?;
            change(key(oid)?, v.version, Change::Approval(v.require_approval))
        }
        (Method::POST, ["preview"]) => {
            get(Query::Preview(body::<Preview>(request).await?.invite_code))
        }
        (Method::POST, ["join"]) => {
            let v: Join = body(request).await?;
            change(
                v.organization_id.to_string(),
                v.version,
                Change::Join {
                    code: v.invite_code,
                    requested: None,
                },
            )
        }
        (Method::POST, ["join-request"]) => {
            let v: Apply = body(request).await?;
            change(
                v.organization_id.to_string(),
                v.version,
                Change::Join {
                    code: v.invite_code,
                    requested: Some(v.role),
                },
            )
        }
        (Method::POST, [oid, "invite-code"]) => change(
            key(oid)?,
            body::<Version>(request).await?.version,
            Change::Rotate,
        ),
        (Method::POST, [oid, "leave"]) => change(
            key(oid)?,
            body::<Version>(request).await?.version,
            Change::Leave,
        ),
        (Method::PUT, [oid, "join-requests", rid, "review"]) => {
            let v: Review = body(request).await?;
            change(
                key(oid)?,
                v.version,
                Change::Review {
                    request: key(rid)?,
                    approved: v.approved,
                    role: v.role,
                },
            )
        }
        (Method::PUT, [oid, "members", tenant]) => {
            let v: SetRole = body(request).await?;
            change(
                key(oid)?,
                v.version,
                Change::Member {
                    tenant: key(tenant)?,
                    role: Some(v.role),
                },
            )
        }
        (Method::DELETE, [oid, "members", tenant]) => {
            let version = request
                .uri()
                .query()
                .and_then(|s| s.strip_prefix("version="))
                .and_then(|s| s.parse().ok())
                .ok_or_else(control::invalid)?;
            change(
                key(oid)?,
                version,
                Change::Member {
                    tenant: key(tenant)?,
                    role: None,
                },
            )
        }
        _ => Err(control::missing()),
    }
}
