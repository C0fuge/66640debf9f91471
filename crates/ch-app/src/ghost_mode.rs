//! An application-wide, durable receipt and typing preference.
use crate::{
    App, Invalidation,
    wire::{Failure, Result},
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub(crate) const KEY: &str = "app.ghost_mode.v1";

impl App {
    pub(crate) async fn ghost_mode(&self) -> Result<Value> {
        let host = self.core.host();
        let enabled = host.ghost_mode();
        let mut limited_platforms = BTreeSet::new();
        if enabled {
            for (row, _) in self.core.accounts().inventory().await? {
                if !row.enabled {
                    continue;
                }
                let plugin = host.plugin(&row.plugin_id);
                if plugin
                    .as_ref()
                    .and_then(|plugin| plugin.state.capabilities())
                    .is_some_and(|caps| caps.ghost_reports_offline())
                {
                    continue;
                }
                let name = plugin
                    .and_then(|plugin| plugin.info.manifest)
                    .map_or(row.plugin_id, |manifest| manifest.name);
                limited_platforms.insert(name);
            }
        }
        Ok(
            json!({"enabled":enabled,"limitedPlatforms":limited_platforms,"deliveryIncomplete":host.ghost_delivery_incomplete()}),
        )
    }

    pub(crate) async fn set_ghost_mode(&self, enabled: bool) -> Result<Value> {
        let _transition = self
            .ghost_transition
            .try_lock()
            .map_err(|_| Failure::Conflict)?;
        if self.core.storage_failed() {
            return Err(Failure::StorageUnavailable);
        }
        if self.stop.is_cancelled() {
            return Err(Failure::Unavailable);
        }
        self.read(move |db| Ok(ch_db::set_setting(db.conn(), KEY, &enabled)?))
            .await?;
        #[cfg(target_os = "linux")]
        if enabled { self.notification_suppression.set_ghost(true); }
        self.core.host().set_ghost_mode(enabled).await;
        #[cfg(target_os = "linux")]
        if !enabled { self.notification_suppression.set_ghost(false); }
        let _ = self.changes.send(Invalidation::GhostMode);
        self.ghost_mode().await.map_err(|_| Failure::OutcomeUnknown)
    }
}
