use super::*;
use crate::enterprise::library::delegated;
use control::delegation as d;

fn bearer(request: &Request<Incoming>) -> Result<String> {
    let all = request.headers().get_all(header::AUTHORIZATION);
    if all.iter().count() != 1 {
        return Err(control::unauthenticated());
    }
    let s = all
        .iter()
        .next()
        .unwrap()
        .to_str()
        .map_err(|_| control::unauthenticated())?;
    let (scheme, secret) = s.split_once(' ').ok_or_else(control::unauthenticated)?;
    if !scheme.eq_ignore_ascii_case("bearer") || secret.len() != 68 {
        return Err(control::unauthenticated());
    }
    Ok(secret.to_owned())
}
fn tools() -> Value {
    let id = json!({"type":"string"});
    let target = json!({"type":"object","properties":{"url":id,"model":id,"proxy":id},"required":["url","model","proxy"],"additionalProperties":false});
    let tool = |name: &str, description: &str, properties: Value, required: Value| json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false}});
    json!([
        tool(
            "knowledge_scopes",
            "List the authorized directory and delivery permissions.",
            json!({}),
            json!([])
        ),
        tool(
            "knowledge_search",
            "Quick search within the selected directory.",
            json!({"query":id,"scope_id":id}),
            json!(["query", "scope_id"])
        ),
        tool(
            "knowledge_evidence",
            "Read an authorized result excerpt.",
            json!({"evidence_id":id}),
            json!(["evidence_id"])
        ),
        tool(
            "knowledge_validate",
            "Check evidence and permission before use.",
            json!({"purpose":{"enum":["read","forward","save"],"type":"string"},"evidence_ids":{"type":"array","items":id,"minItems":1,"maxItems":10},"target":target}),
            json!(["purpose", "evidence_ids"])
        )
    ])
}
pub(super) async fn handle(
    http: &Arc<Http>,
    request: Request<Incoming>,
    req: &str,
    disconnected: CancellationToken,
) -> Result<HttpResponse> {
    let path = request.uri().path().to_owned();
    let mcp = path == "/v1/mcp";
    let key = bearer(&request)?;
    let expected = if path.starts_with("/v1/me") {
        Method::GET
    } else {
        Method::POST
    };
    if *request.method() != expected {
        return Err(Rejected(405, "method_not_allowed", "请求方法错误").into());
    }
    let c = &http.control;
    let ok = |v| response(StatusCode::OK, v);
    let aud = if mcp { "mcp" } else { "rest" };
    let method = match path.as_str() {
        "/v1/delegation/resolve" => {
            return Ok(ok(d::resolve_mapping(c, &key, body(request).await?, req)?))
        }
        "/v1/delegation/start" => {
            let mut value = d::start(c, &key, body(request).await?, req)?;
            let id = value["request_id"].as_str().ok_or_else(control::stale)?;
            // Never build an approval URL from client-supplied redirect fields or headers.
            let link = format!("{}/#delegation={id}", http.identity.base.trim_end_matches('/'));
            value["approval_url"] = json!(link);
            return Ok(ok(value));
        }
        "/v1/delegation/exchange" => {
            return Ok(ok(d::exchange(c, &key, body(request).await?, req)?))
        }
        "/v1/delegation/revoke" => return Ok(ok(d::revoke(c, &key, req)?)),
        "/v1/me" => "me",
        "/v1/me/knowledge-scopes" => "knowledge_scopes",
        "/v1/knowledge/search" => "knowledge_search",
        "/v1/knowledge/evidence" => "knowledge_evidence",
        "/v1/knowledge/validate" => "knowledge_validate",
        "/v1/mcp" => "rpc",
        _ => return Err(control::missing()),
    };
    let a = c.read(|db| d::resolve(db, &key, aud))?;
    events::identify(req, Some(&a.tenant), "member", &a.member, false);
    let permit = http.admission.enter(&a.tenant, req)?;
    let mut args: Value = if expected == Method::POST {
        body(request).await?
    } else {
        json!({})
    };
    let mut id = Value::Null;
    let mut op = method;
    let rpc = |id: &Value, v: Value| ok(json!({"jsonrpc":"2.0","id":id,"result":v}));
    if mcp {
        id = args["id"].clone();
        if args["jsonrpc"] != "2.0" {
            return Err(control::invalid());
        }
        match args["method"].as_str() {
            Some("initialize") => {
                return Ok(rpc(
                    &id,
                    json!({"protocolVersion":"2025-03-26","capabilities":{"tools":{}},"serverInfo":{"name":"super-sag-delegated","version":sag_protocol::BUILD_VERSION}}),
                ))
            }
            Some("notifications/initialized") if id.is_null() => {
                return Ok(Response::builder().status(202).body(
                    http_body_util::Full::new(Bytes::new())
                        .map_err(|never| match never {})
                        .boxed(),
                )?)
            }
            Some("ping") => return Ok(rpc(&id, json!({}))),
            Some("tools/list") => return Ok(rpc(&id, json!({"tools":tools()}))),
            Some("tools/call") => {
                op = match args["params"]["name"].as_str() {
                    Some("knowledge_scopes") => "knowledge_scopes",
                    Some("knowledge_search") => "knowledge_search",
                    Some("knowledge_evidence") => "knowledge_evidence",
                    Some("knowledge_validate") => "knowledge_validate",
                    _ => {
                        return Ok(ok(
                            json!({"jsonrpc":"2.0","id":id,"error":{"code":-32602,"message":"Unknown tool"}}),
                        ))
                    }
                };
                args = args["params"]["arguments"].take();
            }
            _ => {
                return Ok(ok(
                    json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Unknown method"}}),
                ))
            }
        }
    }
    if op == "knowledge_scopes" && args != json!({}) {
        return Ok(ok(
            json!({"jsonrpc":"2.0","id":id,"error":{"code":-32602,"message":"Invalid arguments"}}),
        ));
    }
    let worker = http.clone();
    let rid = req.to_owned();
    let stop = disconnected.child_token();
    let _guard = stop.clone().drop_guard();
    let inspect = stop.clone();
    let check_key = key.clone();
    let mut job = tokio::task::spawn_blocking(move || {
        let r = delegated::execute(
            &worker.library,
            &worker.control,
            &key,
            &a,
            op,
            args,
            &rid,
            &stop,
        );
        (r, permit)
    });
    let (result, hold) = loop {
        tokio::select! {
        biased;
        _=disconnected.cancelled()=>return Err(control::stale()),
        result=&mut job=>break result?,
        _=tokio::time::sleep(Duration::from_millis(100))=>{
        if let Err(e)=c.read(|db|d::resolve(db,&check_key,aud)){inspect.cancel();return Err(e)}
        }
        }
    };
    let response = if mcp {
        match result {
            Ok(v) => rpc(
                &id,
                json!({"content":[{"type":"text","text":v.to_string()}],"structuredContent":v,"isError":false}),
            ),
            Err(e)
                if matches!(
                    e.downcast_ref::<Rejected>(),
                    Some(Rejected(400 | 403 | 404 | 409, _, _))
                ) =>
            {
                let err = api_error(e);
                rpc(
                    &id,
                    json!({"isError":true,"content":[{"type":"text","text":err.code}]}),
                )
            }
            Err(e) => return Err(e),
        }
    } else {
        ok(result?)
    };
    Ok(hold.hold(response))
}
