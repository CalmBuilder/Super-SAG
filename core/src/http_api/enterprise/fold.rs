use super::{api_error, control, guarded, header, Arc, BodyExt, Bytes, CancellationToken, Frame, Http,
    HttpResponse, Response, Scope, StreamBody};
use anyhow::Result;
use rusqlite::params;
use sag_protocol::FoldDocument;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::mpsc;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Input {
    document: FoldDocument,
    file_id: Option<String>,
    folder_id: Option<String>,
    revision: Option<i64>,
    source_hash: Option<String>,
}

#[derive(Clone)]
struct Target {
    file_id: Option<String>,
    folder_id: Option<String>,
    revision: Option<i64>,
    source_hash: Option<String>,
}

fn verify(http: &Http, caller: &Scope, target: &Target) -> Result<()> {
    match (&target.file_id, &target.folder_id, target.revision, &target.source_hash) {
        (Some(id), None, Some(revision), Some(expected)) => {
            let (service, file) = http.library.authorized_file(&http.control, caller, id)?;
            if file.revision != revision { return Err(control::stale()); }
            let document = service.store.document(&file.path).map_err(|_| control::stale())?;
            if &document.hash != expected { return Err(control::stale()); }
            if document.source_path.is_some() {
                let verified: bool = service.store.connection().query_row(
                    "SELECT EXISTS(SELECT 1 FROM conversions WHERE source=? AND output=? AND output_hash=?
                     AND valid=1 AND substr(source_hash,-64)=?)",
                    params![crate::store::path_text(&file.path)?,document.path,document.hash,file.sha256],
                    |row| row.get(0),
                )?;
                if !verified { return Err(control::stale()); }
            }
        }
        (None, Some(folder), None, None) => {
            http.library.writable_folder(&http.control, caller, folder)?;
        }
        _ => return Err(control::invalid()),
    }
    http.control.read_scoped(caller, |_, _| Ok(()))
}

async fn run(http: &Http, caller: &Scope, input: Input, disconnect: &CancellationToken,
    cancel: &CancellationToken, events: &mpsc::Sender<serde_json::Value>) -> Result<sag_protocol::FoldResult> {
    let service = http.library.service(&http.control, caller)?;
    let target = Target { file_id:input.file_id, folder_id:input.folder_id,
        revision:input.revision, source_hash:input.source_hash };
    let check = || -> Result<()> {
        if cancel.is_cancelled() || disconnect.is_cancelled() { return Err(control::stale()); }
        verify(http, caller, &target)
    };
    check()?;
    let settings = service.store.settings()?;
    let client = service.model_http().client(&settings.model_proxy)?;
    let result = guarded(http, caller, disconnect, cancel,
        crate::document_fold::generate_scoped(&client, &service.data_dir, &settings, &input.document,
            cancel, Some(&check), |stage, percent| {
                if cancel.is_cancelled() || http.control.read_scoped(caller, |_, _| Ok(())).is_err() {
                    cancel.cancel();
                    return;
                }
                let _ = events.try_send(json!({"type":"progress","stage":stage,"percent":percent}));
            })).await?;
    check()?;
    Ok(result)
}

pub(super) fn launch(http: Arc<Http>, caller: Scope, input: Input,
    disconnect: CancellationToken, request_id: String) -> HttpResponse {
    let (tx, rx) = mpsc::channel(32);
    let cancel = CancellationToken::new();
    let task_cancel = cancel.clone();
    let state = http.clone();
    let scope = caller.clone();
    let target = Target { file_id:input.file_id.clone(), folder_id:input.folder_id.clone(),
        revision:input.revision, source_hash:input.source_hash.clone() };
    tokio::spawn(async move {
        let result = run(&state, &scope, input, &disconnect, &task_cancel, &tx).await;
        if !task_cancel.is_cancelled() {
            let event = match result {
                Ok(value) => json!({"type":"complete","value":value}),
                Err(error) => {
                    let error = api_error(error);
                    json!({"type":"error","message":error.message,"code":error.code})
                }
            };
            let _ = tx.send(event).await;
        }
    });
    let frames = futures_util::stream::unfold((rx,http,caller,target,cancel.drop_guard()),
        |(mut rx,http,scope,target,guard)| async move {
            let value = rx.recv().await?;
            if http.control.read_scoped(&scope, |_, _| Ok(())).is_err() { return None; }
            if value["type"] == "complete" && verify(&http, &scope, &target).is_err() { return None; }
            Some((Ok::<_,std::convert::Infallible>(Frame::data(Bytes::from(format!("{value}\n")))),
                (rx,http,scope,target,guard)))
        });
    Response::builder().header(header::CONTENT_TYPE,"application/x-ndjson; charset=utf-8")
        .header(header::CACHE_CONTROL,"no-store").header("x-request-id",request_id)
        .body(StreamBody::new(frames).boxed()).expect("fold stream response")
}
