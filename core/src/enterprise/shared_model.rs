// Guard the actual HTTP attempt as well as the higher-level model/tool calls.
// The task-local scope follows the request future, including retries and protocol fallback.
use super::{
    control::{self, Control, Scope},
    library::{shared::Destination, SearchAccess},
};
use anyhow::Result;
use sag_protocol::types::{ModelConfig, ModelProxy};
use std::sync::Arc;

tokio::task_local! { static OUTBOUND: Guard; }

#[derive(Clone)]
pub(crate) struct Guard {
    pub access: Arc<SearchAccess>,
    pub control: Arc<Control>,
    pub caller: Scope,
    pub proxy: ModelProxy,
}

fn blocked() -> anyhow::Error {
    control::Rejected(
        403,
        "shared_model_denied",
        "来源部门未允许当前模型或网络路径，可直接阅读共享正文",
    )
    .into()
}

impl Guard {
    pub(crate) fn check(&self) -> Result<()> {
        self.access.check_revisions()?;
        self.access.check(&self.control, &self.caller)
    }
    pub(crate) fn permit(&self, config: &ModelConfig, scorer: bool) -> Result<()> {
        if !self.access.shared.is_empty() {
            self.client(&crate::models::endpoint(config, scorer), &config.model)?;
        }
        Ok(())
    }
    fn client(&self, url: &str, model: &str) -> Result<reqwest::Client> {
        let (proxy, client) =
            sag_client::network_proxy::shared_transport(&self.proxy, url).map_err(|_| blocked())?;
        let dest = Destination {
            url: url.into(),
            model: model.into(),
            proxy,
        };
        dest.validate().map_err(|_| blocked())?;
        if !self.access.allows(&dest) {
            return Err(blocked());
        }
        self.access.verify_bytes()?;
        self.check()?;
        Ok(client)
    }
    pub(crate) async fn run<F: std::future::Future>(&self, work: F) -> F::Output {
        if self.access.shared.is_empty() {
            work.await
        } else {
            OUTBOUND.scope(self.clone(), work).await
        }
    }
}

pub(crate) fn before_send(
    url: &str,
    payload: &serde_json::Value,
) -> Result<Option<reqwest::Client>> {
    OUTBOUND
        .try_with(|guard| {
            guard
                .client(url, payload["model"].as_str().ok_or_else(blocked)?)
                .map(Some)
        })
        .unwrap_or(Ok(None))
}
