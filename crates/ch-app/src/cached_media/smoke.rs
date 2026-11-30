//! Feature-only isolated input, never renderer or user filesystem authority.
use super::*;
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
        match super::thumbnail_smoke::prepare(&app,image.bytes).await {
            Ok(recipe)=>Ok((app,selections,recipe)),Err(error)=>{app.shutdown().await;Err(error)},
        }
    }
}
