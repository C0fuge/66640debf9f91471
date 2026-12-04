//! Feature-only real App→Host profile proof and ProfilePhoto byte-purpose smoke.
use super::*;
use ch_core::runtime::{NewAccount, SpecDefaults};
use std::{io, os::unix::fs::PermissionsExt};
const PEER: &str = r#"import json,os,sys
cache=None
for line in sys.stdin:
    f=json.loads(line);m=f.get('method');rid=f.get('id');p=f.get('params',{})
    if rid is None:continue
    r={}
    if m=='initialize':r={'api_version':'1.11.0','capabilities':{'profile':True,'profile.photos':True}}
    elif m=='account.start':cache=p['cache_dir']
    elif m=='profile.get':r={'profile':{'user_id':'1','display_name':'Synthetic literal <profile>'}}
    elif m=='profile.photos':
        assert p=={'account_id':'profile-photo-owner','user_id':'1','limit':1}
        r={'paths':[os.path.join(cache,'profile.png')]}
    print(json.dumps({'jsonrpc':'2.0','id':rid,'result':r}),flush=True)
    if m=='account.start':print(json.dumps({'jsonrpc':'2.0','method':'status','params':{'account_id':p['account_id'],'state':'connected','me':{'id':'1'}}}),flush=True)
    if m=='shutdown':break
"#;
impl App {
    /// Adds only one synthetic peer to the existing isolated smoke App. WebKit
    /// obtains the purpose proof and real descriptor via ordinary JSON methods.
    pub async fn prepare_profile_photo_smoke(&self, png: &[u8]) -> io::Result<Value> {
        if self._demo.is_none() || static_image::recognize(png).is_err() {
            return Err(io::Error::other("invalid isolated profile photo fixture"));
        }
        let folder = self.core.data_dir().join("plugins/profile_photo_fixture");
        std::fs::create_dir_all(&folder)?;
        let script = folder.join("peer.py");
        std::fs::write(&script, PEER)?;
        std::fs::write(folder.join("plugin.json"),json!({"id":"profile_photo_fixture","name":"Synthetic profile photo","version":"0.0.0","api_version":"1.11.0","entry":["python3","-B","-s",script],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string())?;
        self.core.host().rescan();
        self.core.accounts().set_spec_defaults(SpecDefaults {
            ghost: true,
            ..Default::default()
        });
        let mut status = self.core.subscribe();
        self.core
            .accounts()
            .add(NewAccount::new("profile_photo_fixture").id("profile-photo-owner"))
            .await
            .map_err(|_| io::Error::other("synthetic profile account failed"))?;
        tokio::time::timeout(Duration::from_secs(10),async {loop {
            let event=status.recv().await.map_err(|_|io::Error::other("synthetic profile status closed"))?;
            if let CoreChange::Ingested {plugin_id,applied}=event&&plugin_id=="profile_photo_fixture"&&applied.account_id=="profile-photo-owner"
                &&applied.changes.iter().any(|change|matches!(change,ch_core::ingest::Change::AccountStatus {state,me,..} if state=="connected"&&me.as_deref()==Some("1"))) {break Ok::<_,io::Error>(());}
        }}).await.map_err(|_|io::Error::other("synthetic profile status timeout"))??;
        let root = self.core.host().config().cache_dir("profile-photo-owner");
        std::fs::create_dir_all(&root)?;
        let path = root.join("profile.png");
        std::fs::write(&path, png)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        Ok(json!({"accountId":"profile-photo-owner","userId":"1"}))
    }
}
