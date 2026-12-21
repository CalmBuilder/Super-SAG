use super::*;
use control::audit::Output;

pub(super) fn is_export(raw: &str) -> bool {
    reqwest::Url::parse(&format!("http://local/?{raw}"))
        .is_ok_and(|u| u.query_pairs().any(|(k, v)| k == "format" && v == "csv"))
}
pub(super) async fn handle(
    http: Arc<Http>,
    request: Request<Incoming>,
    session: Session,
    id: String,
    stop: CancellationToken,
) -> Result<HttpResponse> {
    let entry = if request.uri().path() == "/enterprise/audit" {
        let header = |k: &str| {
            request
                .headers()
                .get(k)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(control::stale)
        };
        Some((
            header("x-sag-tenant")?.to_owned(),
            header("x-sag-scope")?
                .parse()
                .map_err(|_| control::stale())?,
        ))
    } else {
        None
    };
    let raw = request.uri().query().unwrap_or_default().to_owned();
    let connection = stop.clone();
    let output = tokio::task::spawn_blocking(move || {
        http.snapshots.query(
            http.control.clone(),
            &session,
            entry.as_ref().map(|(t, v)| (t.as_str(), *v)),
            &id,
            &raw,
            stop,
        )
    })
    .await??;
    let export = match output {
        Output::Csv(export) => export,
        Output::Page(page) => {
            let mut reply = response(StatusCode::OK, page);
            reply.headers_mut().insert(
                header::CACHE_CONTROL,
                header::HeaderValue::from_static("no-store"),
            );
            return Ok(reply);
        }
    };
    // Hyper does not poll the body while the transport is backpressured.
    // Stop the connection even if the next batch is never requested.
    let finished = CancellationToken::new();
    let guard = finished.clone().drop_guard();
    let deadline = export.deadline();
    tokio::spawn(async move {
        tokio::select! {
            biased;
            _=finished.cancelled()=>{},
            _=tokio::time::sleep_until(deadline.into())=>connection.cancel(),
        }
    });
    let frames = futures_util::stream::unfold((export, guard), |(mut e, guard)| async move {
        let (bytes, e) = tokio::task::spawn_blocking(move || {
            let bytes = e.next().ok().flatten()?;
            Some((bytes, e))
        })
        .await
        .ok()??;
        Some((
            Ok::<_, std::convert::Infallible>(Frame::data(Bytes::from(bytes))),
            (e, guard),
        ))
    });
    Ok(Response::builder()
        .header(header::CONTENT_TYPE, "text/csv; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .body(StreamBody::new(frames).boxed())?)
}

pub(super) async fn schedule(control: Arc<Control>, stop: CancellationToken) {
    loop {
        let delay = 86400 - control::now().rem_euclid(86400);
        tokio::select! {
            _=stop.cancelled()=>return,
            _=tokio::time::sleep(Duration::from_secs(delay as u64))=>{}
        }
        let cutoff = control::now() - 90 * 86400;
        while !stop.is_cancelled() {
            let db = control.clone();
            match tokio::task::spawn_blocking(move || db.purge_audit(cutoff)).await {
                Ok(Ok(1000)) => continue,
                Ok(Ok(_)) => break,
                _ => {
                    eprintln!("企业审计过期清理失败");
                    break;
                }
            }
        }
    }
}
