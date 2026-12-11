//! Feature-only isolated input, never renderer or user filesystem authority.
use super::*;
use ch_db::{ConversationRow, MessageRow};
use std::{io, os::unix::fs::PermissionsExt};
/// Static synthetic bytes provided by the separately compiled native smoke harness.
/// No paths, configuration or secrets can be supplied.
pub struct CachedMediaSmokeAsset {
    /// One of image, audio or video, used to seed a synthetic attachment category.
    pub kind:&'static str,
    /// An embedded, finite synthetic asset, never read from a user path.
    pub bytes:&'static [u8],
}
impl App {
    /// Open a disposable no-start Core with MemorySecretStore and genuine History
    /// selections. Returns complete History-open params plus an account-only
    /// thumbnail recipe. A separate synthetic peer is explicitly started; the
    /// harness obtains its real sticker proof through ordinary JSON operations.
    /// No viewer session or thumbnail proof is fabricated/pre-opened.
    pub async fn cached_media_smoke_fixture(assets:&'static [CachedMediaSmokeAsset])->std::io::Result<(App,Vec<Value>,Value)> {
        let image=assets.iter().find(|asset|asset.kind=="image").ok_or_else(||std::io::Error::other("synthetic thumbnail image is required"))?;
        let values:Vec<_>=assets.iter().map(|asset|(asset.kind,asset.bytes)).collect();let (app,selections)=super::fixtures::build(&values).await?;
        let prepared = async {
            prepare_chat_thumbnail(&app, image.bytes).await?;
            super::thumbnail_smoke::prepare(&app, image.bytes).await
        }.await;
        match prepared {
            Ok(recipe)=>Ok((app,selections,recipe)),Err(error)=>{app.shutdown().await;Err(error)},
        }
    }
}

async fn prepare_chat_thumbnail(app: &App, png: &[u8]) -> io::Result<()> {
    let path = app.core.host().config().cache_dir("owner").join("chat-list-preview.png");
    std::fs::write(&path, png)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    let media: Media = serde_json::from_value(json!({"kind":"photo", "thumb_path":path, "has_spoiler":false}))
        .map_err(|_| io::Error::other("synthetic chat thumbnail metadata failed"))?;
    app.core.ingest().with_ingest(move |ingest| -> ch_db::Result<()> {
        let tx = ingest.db().transaction()?;
        let chat = ch_db::insert_conversation(&tx, &ConversationRow {
            account_id: "owner".into(), chat_id: "chat-list-preview".into(), kind: "dm".into(),
            created_at: 1, last_message_at: Some(2), last_message_kind: Some("photo".into()),
            last_message_preview: Some("Synthetic preview".into()), ..Default::default()
        })?;
        ch_db::insert_message(&tx, &MessageRow {
            conversation_id: chat, message_id: "preview-image".into(), direction: "in".into(),
            sent_at: 2, created_at: 2, updated_at: 2, text: Some("Synthetic preview".into()),
            media: Some(media), ..Default::default()
        })?;
        tx.commit().map_err(ch_db::Error::from)
    }).await.map_err(|_| io::Error::other("synthetic chat thumbnail writer unavailable"))?
        .map_err(|_| io::Error::other("synthetic chat thumbnail transaction failed"))
}
