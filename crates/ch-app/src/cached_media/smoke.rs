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
    /// selections. Returns complete openCachedMedia parameter objects in input
    /// order and opens no viewer session; the harness exercises actual JSON ops.
    pub async fn cached_media_smoke_fixture(assets:&'static [CachedMediaSmokeAsset])->std::io::Result<(App,Vec<Value>)> {
        let values:Vec<_>=assets.iter().map(|asset|(asset.kind,asset.bytes)).collect();super::fixtures::build(&values).await
    }
}
