//! Isolated synthetic fixture construction only, never normal app configuration.
use super::*;
use ch_core::{host::MemorySecretStore,runtime::{CoreConfig,NewAccount}};
use ch_db::types::{ConversationRow,MessageRow};
use std::io;

pub(super) async fn build(assets:&[(&str,&[u8])])->io::Result<(App,Vec<Value>)> {
    if assets.is_empty()||assets.len()>3||assets.iter().any(|(kind,bytes)|!matches!(*kind,"image"|"audio"|"video")||bytes.is_empty()||bytes.len() as u64>FILE_LIMIT) {return Err(io::Error::other("invalid synthetic media assets"));}
    let temporary=tempfile::tempdir()?;let root=temporary.path().to_owned();let plugin=root.join("plugins/media_fixture");std::fs::create_dir_all(&plugin)?;
    std::fs::write(plugin.join("plugin.json"),json!({"id":"media_fixture","name":"Synthetic media","version":"0.0.1","api_version":"1.2.0",
        "entry":["python3","-I","-c","pass"],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string())?;
    let mut config=CoreConfig::new(&root,Arc::new(MemorySecretStore::new()));config.autostart=false;
    let app=App::open(config,Some(temporary)).await.map_err(|_|io::Error::other("isolated media startup failed"))?;
    let result=async {
        app.core.accounts().add(NewAccount::new("media_fixture").id("owner").no_start()).await.map_err(|_|io::Error::other("synthetic owner failed"))?;
        let cache=app.core.host().config().cache_dir("owner");std::fs::create_dir_all(&cache)?;
        let mut rows=Vec::new();
        for (index,(kind,bytes)) in assets.iter().enumerate() {
            let file=cache.join(format!("fixture-{index}.bin"));std::fs::write(&file,bytes)?;
            let kind=match *kind {"image"=>"photo","audio"=>"music",_=>"video"};
            let media:Media=serde_json::from_value(json!({"kind":kind,"path":file.to_string_lossy(),"filename":"Literal <synthetic>","bytes":bytes.len()})).map_err(|_|io::Error::other("synthetic media failed"))?;
            rows.push((format!("media-{index}"),media));
        }
        app.core.ingest().with_ingest(move|ingest|->ch_db::Result<()> {
            let tx=ingest.db().transaction()?;
            let chat=ch_db::insert_conversation(&tx,&ConversationRow {account_id:"owner".into(),chat_id:"chat".into(),kind:"group".into(),created_at:1,..Default::default()})?;
            for (id,media) in rows {ch_db::insert_message(&tx,&MessageRow {conversation_id:chat,message_id:id,direction:"in".into(),sent_at:1,created_at:1,media:Some(media),..Default::default()})?;}
            tx.commit().map_err(ch_db::Error::from)
        }).await.map_err(|_|io::Error::other("synthetic cache seed writer unavailable"))?
            .map_err(|error|io::Error::other(format!("synthetic cache seed transaction failed: {error:?}")))?;
        let thread=json!({"accountId":"owner","chatId":"chat","topicId":null});
        let history=app.request(json!({"method":"history","params":{"thread":thread,"window":{"kind":"latest"},"limit":32}})).await;
        if history["ok"]!=true||!history["value"]["ownerContext"].is_object() {return Err(io::Error::other("genuine synthetic History failed"));}
        let mut params=Vec::new();
        let items=history["value"]["items"].as_array().ok_or_else(||io::Error::other("genuine synthetic History items failed"))?;
        for index in 0..assets.len() {
            let message=items.iter().find(|item|item["kind"]=="message"&&item["message"]["messageId"]==format!("media-{index}")).map(|item|&item["message"]).ok_or_else(||io::Error::other("actual synthetic row missing"))?;
            params.push(json!({"thread":thread,"selection":{"messageId":message["messageId"],"rowKey":message["rowKey"],"ownerContext":history["value"]["ownerContext"]}}));
        }
        Ok(params)
    }.await;
    match result {Ok(params)=>Ok((app,params)),Err(error)=>{app.shutdown().await;Err(error)}}
}
