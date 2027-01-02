//! Streaming responses retain the permit until the response body is dropped.
use super::{Arc, BodyExt, CancellationToken, Control, HttpResponse};
pub(super) use crate::enterprise::control::concurrency::Admission;
use crate::enterprise::control::concurrency::Permit;
use std::time::Duration;

impl Permit {
    pub(super) fn hold(self, response: HttpResponse) -> HttpResponse {
        // Streaming responses outlive the handler. Drop with the body on EOF or disconnect.
        response.map(|body| {
            body.map_frame(move |frame| {
                let _keep_alive = &self;
                frame
            })
            .boxed()
        })
    }
}

pub(super) fn metered(path: &str) -> bool {
    matches!(
        path,
        "/enterprise/events"
            | "/enterprise/ask"
            | "/enterprise/search"
            | "/enterprise/summary"
            | "/enterprise/file/fold"
            | "/enterprise/upload"
            | "/enterprise/attachment"
            | "/enterprise/file/download"
            | "/enterprise/explore/overview"
            | "/enterprise/explore/graph"
            | "/enterprise/explore/evidence"
    )
}

// A single worker checkpoints changed departments. Flush once more after the
// listener drains. Failed writes stay dirty and are retried on the next pass.
pub(super) async fn checkpoint(
    admission: Arc<Admission>,
    control: Arc<Control>,
    stop: CancellationToken,
) -> anyhow::Result<()> {
    loop {
        let final_pass = tokio::select! {
            _ = stop.cancelled() => true,
            _ = tokio::time::sleep(Duration::from_secs(2)) => false,
        };
        let (state, db) = (admission.clone(), control.clone());
        let result = tokio::task::spawn_blocking(move || state.flush(&db)).await?;
        if final_pass {
            return result;
        }
        if result.is_err() {
            eprintln!("部门并发历史写入失败，将重试");
        }
    }
}
