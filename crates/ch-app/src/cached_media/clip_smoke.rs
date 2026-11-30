//! Feature-only genuine synthetic Host purpose flow; no user account or paths.
use super::*;
use ch_core::runtime::{NewAccount,SpecDefaults};
use std::{io,os::unix::fs::PermissionsExt};
const PEER:&str=r#"import json,os,sys
cache=None
for line in sys.stdin:
    frame=json.loads(line);method=frame.get('method');rid=frame.get('id');p=frame.get('params',{})
    if rid is None: continue
    result={}
    if method=='initialize': result={'api_version':'1.3.0','plugin_version':'0.0.0','capabilities':{'stickers':True,'stickers.play':True}}
    elif method=='account.start': cache=p['cache_dir']
    elif method=='stickers.recent': result={'stickers':[{'id':'issued.synthetic.video','format':'video','emoji':'Literal <synthetic>','width':512,'height':512}]}
    elif method=='stickers.clip':
        if p['sticker_id']!='issued.synthetic.video':
            print(json.dumps({'jsonrpc':'2.0','id':rid,'error':{'code':-32004,'message':'Synthetic unknown receipt','data':{'code':'NOT_FOUND'}}}),flush=True);continue
        result={'path':os.path.join(cache,'clip.webm')}
    elif method=='messages.fetch_recent': result={'messages':[]}
    print(json.dumps({'jsonrpc':'2.0','id':rid,'result':result}),flush=True)
    if method=='account.start': print(json.dumps({'jsonrpc':'2.0','method':'status','params':{'account_id':p['account_id'],'state':'connected','me':{'id':'synthetic-self'}}}),flush=True)
    if method=='shutdown': break
"#;
pub(super) async fn prepare(app:&App,webm:&[u8])->io::Result<Value> {
    // This module is feature-only and its only caller has just constructed the
    // actual TempDir/MemorySecretStore fixture; normal constructors stay private.
    if app._demo.is_none()||sticker_webm::recognize(webm).is_err() {return Err(io::Error::other("invalid isolated clip fixture"));}
    let folder=app.core.data_dir().join("plugins/clip_fixture");std::fs::create_dir_all(&folder)?;let script=folder.join("peer.py");std::fs::write(&script,PEER)?;
    std::fs::write(folder.join("plugin.json"),json!({"id":"clip_fixture","name":"Synthetic video clip","version":"0.0.0","api_version":"1.3.0","entry":["python3","-B","-s",script],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string())?;
    app.core.host().rescan();app.core.accounts().set_spec_defaults(SpecDefaults {ghost:true,..Default::default()});let mut status=app.core.subscribe();
    app.core.accounts().add(NewAccount::new("clip_fixture").id("clip-owner")).await.map_err(|_|io::Error::other("synthetic clip account failed"))?;
    tokio::time::timeout(Duration::from_secs(10),async {loop {
        let change=status.recv().await.map_err(|_|io::Error::other("synthetic clip status closed"))?;
        if let CoreChange::Ingested {plugin_id,applied}=change&&plugin_id=="clip_fixture"&&applied.account_id=="clip-owner"
            &&applied.changes.iter().any(|change|matches!(change,ch_core::ingest::Change::AccountStatus {state,me,..} if state=="connected"&&me.as_deref()==Some("synthetic-self"))) {break Ok::<_,io::Error>(());}
    }}).await.map_err(|_|io::Error::other("synthetic clip status timeout"))??;
    let cache=app.core.host().config().cache_dir("clip-owner");std::fs::create_dir_all(&cache)?;let file=cache.join("clip.webm");std::fs::write(&file,webm)?;std::fs::set_permissions(file,std::fs::Permissions::from_mode(0o600))?;
    // No preview proof/descriptor is fabricated or pre-opened. WebKit requests the
    // real metadata, proof and clip JSON operations itself, sequentially.
    Ok(json!({"accountId":"clip-owner"}))
}

impl App {
    /// Prepare a genuine, isolated Video proof source for the native WebKit
    /// harness. The caller supplies only synthetic finite VP9 WebM bytes.
    pub async fn prepare_sticker_clip_smoke(&self,webm:&[u8])->io::Result<Value> {prepare(self,webm).await}
}
