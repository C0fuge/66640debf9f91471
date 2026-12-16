//! Core-only source regressions. Real private inodes and publisher/SQL/ownership;
//! chooser/ingress and actual Host source drain belong to their integration gates.
use super::*;
use crate::{host::MemorySecretStore, runtime::{Core,CoreConfig,NewAccount,RuntimeError},
    managed_stage::{CopyDescription,CopyInput,ReadyDiscard,manifest::{Scope,Intent,PhotoPurpose}}};
use serde_json::{Value,json};
use std::{io::Read,os::{fd::AsRawFd,unix::fs::PermissionsExt},time::Duration};

const STAGE:&str="11111111111111111111111111111111";
const ATTEMPT:&str="33333333333333333333333333333333";

fn png_bytes()->Vec<u8> {
    let mut bytes=Vec::new();
    {
        let mut encoder=png::Encoder::new(&mut bytes,160,160);
        encoder.set_color(png::ColorType::Rgb);encoder.set_depth(png::BitDepth::Eight);
        let mut writer=encoder.write_header().unwrap();
        let pixels=(0..160*160).flat_map(|i| {
            let x=i%160;let y=i/160;
            if !(4..156).contains(&x) || !(4..156).contains(&y) {[255,255,255]}
            else if x<80 && y<80 {[255,0,0]} else if x>=80 && y<80 {[0,255,0]}
            else if x<80 {[0,0,255]} else {[255,255,0]}
        }).collect::<Vec<u8>>();
        writer.write_image_data(&pixels).unwrap();writer.finish().unwrap();
    }
    bytes
}
struct RealInput {file:File,original:Fingerprint}
impl Read for RealInput {
    fn read(&mut self,bytes:&mut [u8])->std::io::Result<usize> {self.file.read(bytes)}
}
impl CopyInput for RealInput {
    fn check(&self)->Result<()> {
        if Fingerprint::from(self.file.metadata()?)!=self.original {return Err(Error::SourceChanged);}Ok(())
    }
    fn publication_check(&self)->Result<()> {self.check()}
}
struct Fixture {temp:tempfile::TempDir,core:Core,png:Vec<u8>}
impl Fixture {
    async fn new()->Self {
        let temp=tempfile::tempdir().unwrap();
        let plugin=temp.path().join("plugins/fixture");std::fs::create_dir_all(&plugin).unwrap();
        std::fs::write(plugin.join("plugin.json"),json!({"id":"fixture","name":"Fixture","version":"0.0.1",
            "api_version":"1.2.0","entry":["python3","-B","-c","pass"],"brand_color":"#123456",
            "multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
        let mut config=CoreConfig::new(temp.path(),Arc::new(MemorySecretStore::new()));config.autostart=false;
        let core=Core::open(config).await.unwrap();
        core.accounts().add(NewAccount::new("fixture").id("owner").no_start()).await.unwrap();
        // Core-only fixture namespace. No process, account session or fake ingress grant.
        let mutation=core.stage_mutations().begin().unwrap();
        std::fs::create_dir_all(core.host().config().upload_dir("owner").parent().unwrap()).unwrap();drop(mutation);
        Self {temp,core,png:png_bytes()}
    }
    async fn binding(&self)->AccountStorageBinding {self.core.accounts().storage_binding_for("owner").await.unwrap()}
    async fn bind_directory(&self)->Arc<crate::runtime::DataDirectoryLock> {
        self.core.drain_initial_references_for_test().await;
        let directory=Arc::new(crate::runtime::DataDirectoryLock::acquire(self.temp.path()).unwrap());
        self.core.bind_data_directory_lock(&directory).unwrap();directory
    }
    async fn copy(&self,id:&str,bytes:&[u8],photo:bool)->Result<Manifest> {
        let path=self.temp.path().join("original.png");std::fs::write(&path,bytes).unwrap();
        let file=File::open(&path).unwrap();let original=Fingerprint::from(file.metadata().unwrap());
        let input=RealInput {file,original};let binding=self.binding().await;
        let description=CopyDescription {stage_id:id.into(),scope:Scope {account:"owner".into(),plugin:"fixture".into(),
            account_created:binding.owner().created_at,chat:"chat".into(),topic:None},created:1,name:"original.png".into(),
            size:bytes.len() as u64,limit:1_048_576,mp4_video:false};
        let result=if photo {self.core.stage_publisher().copy_group_photo(binding,description,input,|_|Ok(())).await}
            else {self.core.stage_publisher().copy(binding,description,input,|_|Ok(())).await};
        assert_eq!(std::fs::read(path).unwrap(),bytes,"copy never changes original selected bytes");result
    }
    async fn ready(&self)->VerifiedPhotoStage {
        self.core.stage_publisher().verify_group_photo_ready(self.binding().await,STAGE.into()).await.unwrap()
    }
    async fn claim(&self)->PhotoStageClaim {
        self.core.stage_publisher().claim_group_photo(self.ready().await,PhotoIntent {
            attempt_id:ATTEMPT.into(),operation:PhotoOperation::Replace}).await.unwrap()
    }
    fn stage(&self)->std::path::PathBuf {self.core.host().config().upload_dir("owner").join(STAGE)}
    fn count(&self,table:&str)->i64 {self.core.open_db().unwrap().conn().query_row(
        &format!("SELECT count(*) FROM {table}"),[],|r|r.get(0)).unwrap()}
    fn no_message_artifacts(&self) {
        for table in ["managed_dispatch","managed_outbox_dispatch","managed_sent_receipt","managed_source_retirement",
            "managed_source_retained","managed_retirement","outbox","message"] {assert_eq!(self.count(table),0,"{table}");}
    }
}

#[tokio::test]
async fn exact_v2_wire_requires_photo_shape_and_preserves_v1_encoding() {
    let f=Fixture::new().await;let manifest=f.copy(STAGE,&f.png,true).await.unwrap();
    let value=serde_json::to_value(&manifest).unwrap();
    assert_eq!(value["version"],2);assert_eq!(value["purpose"],"group_photo");
    assert_eq!(value["image"],json!({"format":"png_rgb8_square_v1","width":160,"height":160}));
    assert_eq!(value["scope"]["topic"],Value::Null);assert_eq!(value["phase"],"ready");
    assert!(serde_json::from_value::<Manifest>(value.clone()).unwrap()==manifest);
    for key in ["version","stage_id","client_id","scope","created","name","size","format","fingerprint","sha256","phase","purpose","image"] {
        let mut invalid=value.clone();invalid.as_object_mut().unwrap().remove(key);
        assert!(serde_json::from_value::<Manifest>(invalid).is_err(),"missing {key}");
    }
    let mut absent_topic=value.clone();absent_topic["scope"].as_object_mut().unwrap().remove("topic");
    assert!(serde_json::from_value::<Manifest>(absent_topic).is_err());
    for (field,bad) in [
        ("purpose",json!(null)),("purpose",json!({"group_photo":null})),("format",json!({"png":null})),
        ("version",json!(1)),("size",json!(true)),("size",json!(1.0)),("size",json!(1048577)),
        ("phase",json!({"ready":null})),("phase",json!({"claimed":{"caption":"","as_file":true,"spoiler":false}})),
        ("phase",json!({"claimed":{"attempt_id":ATTEMPT,"operation":{"replace":null}}})),
        ("phase",json!({"claimed":{"attempt_id":STAGE,"operation":"replace"}})),
    ] {
        let mut invalid=value.clone();invalid[field]=bad;
        assert!(serde_json::from_value::<Manifest>(invalid).is_err(),"invalid {field}");
    }
    for (field,bad) in [("topic",json!("topic")),("width",json!(159)),("height",json!(161)),("format",json!("png"))] {
        let mut invalid=value.clone();
        if field=="topic" {invalid["scope"][field]=bad;} else {invalid["image"][field]=bad;}
        assert!(serde_json::from_value::<Manifest>(invalid).is_err());
    }
    let raw=serde_json::to_string(&manifest).unwrap();
    assert!(serde_json::from_str::<Manifest>(&raw.replacen("\"version\":2","\"version\":2,\"version\":2",1)).is_err());
    let mut claimed=value.clone();claimed["phase"]=json!({"claimed":{"attempt_id":ATTEMPT,"operation":"replace"}});
    let raw=serde_json::to_string(&claimed).unwrap();
    assert!(serde_json::from_str::<Manifest>(&raw.replacen("\"operation\":\"replace\"","\"operation\":\"replace\",\"operation\":\"set\"",1)).is_err());
    let mut file=manifest;file.version=1;file.purpose=None;file.image=None;
    file.phase=Phase::Claimed(Intent {caption:" literal ".into(),as_file:true,spoiler:false, silent: false, schedule_at: None, recording_reply: None });
    let file_value=serde_json::to_value(&file).unwrap();
    assert!(file_value.get("purpose").is_none() && file_value.get("image").is_none());
    assert_eq!(file_value["phase"],json!({"claimed":{"caption":" literal ","as_file":true,"spoiler":false}}));
    assert!(serde_json::from_value::<Manifest>(file_value).unwrap()==file);
    f.core.shutdown().await;
}

#[tokio::test]
async fn actual_retained_photo_source_has_exact_snapshot_no_sendfile_and_v1_envelopes() {
    let f=Fixture::new().await;let manifest=f.copy(STAGE,&f.png,true).await.unwrap();
    assert!(VerifiedStageBinding::verify_ready(&f.binding().await,STAGE,1_048_576,|_|panic!("purpose mismatch before file payload scan")).is_err());
    let ready=f.ready().await;
    assert!(matches!(f.core.stage_publisher().read_group_photo_range(ready,0,65537).await,Err(Error::Integrity)));
    let (ready,range)=f.core.stage_publisher().read_group_photo_range(f.ready().await,0,32).await.unwrap();
    assert_eq!(range,&f.png[..32]);drop(ready);
    let claim=f.claim().await;let sources=f.core.managed_sources();
    let retained=f.core.stage_publisher().retain_photo_claim(claim,sources.clone()).await.unwrap();
    assert_eq!(retained.snapshot().bytes(),f.png);assert_eq!(retained.snapshot().source(),&manifest.photo_source().unwrap());
    assert!(matches!(retained.manifest().phase,Phase::PhotoConsumed(_)));
    assert_eq!(retained.manifest().purpose,Some(PhotoPurpose::GroupPhoto));
    assert_eq!(f.count("managed_source"),1);f.no_message_artifacts();
    let db=f.core.open_db().unwrap();
    let (version,birth,identity,intent,state,settled):(i64,String,String,String,String,Option<i64>)=db.conn().query_row(
        "SELECT b.version,b.identity_json,s.fingerprint_json,s.intent_json,s.state,s.settled_dispatch_id
        FROM managed_stage_publication b JOIN managed_source s ON s.id=b.source_id",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?))).unwrap();
    let birth:Value=serde_json::from_str(&birth).unwrap();let identity_value:Value=serde_json::from_str(&identity).unwrap();
    assert_eq!(version,1);assert_eq!(birth["version"],1);assert_eq!(birth["manifest"]["version"],2);
    assert_eq!(identity_value["version"],1);assert_eq!(identity_value["manifest"]["version"],2);
    assert_eq!(serde_json::from_str::<Value>(&intent).unwrap(),json!({"kind":"group_photo","attempt_id":ATTEMPT,
        "operation":"replace","account_id":"owner","chat_id":"chat","path":retained.path().to_str().unwrap()}));
    assert_eq!(state,"retained");assert!(settled.is_none());
    let parsed=StageIdentity::from_persisted_json(&identity).unwrap();assert!(parsed.request().is_err());
    assert!(sources.owner_barriers().take_dispatch(&manifest.client_id).is_err());
    assert!(sources.owner_barriers().take_retirement(0,None).unwrap().is_none());
    assert!(VerifiedStageBinding::check_retained(&f.binding().await,&parsed,|_|panic!("no photo recovery byte read")).is_err());
    // Same live owner keeps the real original directory flock and storage guard.
    let probe=File::open(f.stage()).unwrap();
    // SAFETY: probe is an actual independently opened directory descriptor.
    assert_ne!(unsafe {libc::flock(probe.as_raw_fd(),libc::LOCK_EX|libc::LOCK_NB)},0);
    let accounts=f.core.accounts().clone();let mut remove=tokio::spawn(async move {accounts.remove("owner").await});
    tokio::time::timeout(Duration::from_secs(5),retained.owner_binding().revocation().cancelled()).await.unwrap();
    assert!(tokio::time::timeout(Duration::from_millis(25),&mut remove).await.is_err());
    drop(retained);
    assert!(matches!(remove.await.unwrap(),Err(RuntimeError::SourceInUse)));
    assert!(f.stage().join("bytes").exists());assert_eq!(f.count("managed_source"),1);
    // Actual release closes the flock, but grants no physical Source retirement.
    assert_eq!(unsafe {libc::flock(probe.as_raw_fd(),libc::LOCK_EX|libc::LOCK_NB)},0);drop(probe);
    f.no_message_artifacts();f.core.shutdown().await;
}

#[tokio::test]
async fn malformed_image_never_becomes_ready_or_a_publication() {
    let f=Fixture::new().await;
    assert!(f.copy(STAGE,b"\x89PNG\r\n\x1a\nheader-only",true).await.is_err());
    assert_eq!(f.count("managed_stage_publication"),0);assert!(!f.stage().exists());f.no_message_artifacts();
    f.core.shutdown().await;
}

#[tokio::test]
async fn claim_sync_uncertainty_never_mints_a_source_or_restores_ready() {
    let f=Fixture::new().await;f.copy(STAGE,&f.png,true).await.unwrap();
    let mut proof=f.ready().await.proof;
    let mut next=proof.manifest.clone();next.phase=Phase::PhotoClaimed(PhotoIntent {attempt_id:ATTEMPT.into(),operation:PhotoOperation::Set});
    let result=proof.publish_phase(next,|file,directory|if directory {Err(std::io::Error::other("synthetic directory sync fault"))} else {file.sync_all()});
    assert!(matches!(result,Err(Error::Unknown)));drop(proof);
    let disk:Manifest=serde_json::from_slice(&std::fs::read(f.stage().join("manifest.json")).unwrap()).unwrap();
    assert!(matches!(disk.phase,Phase::PhotoClaimed(_)));assert_eq!(f.count("managed_source"),0);
    assert!(f.core.stage_publisher().verify_group_photo_ready(f.binding().await,STAGE.into()).await.is_err());
    assert!(f.core.stage_publisher().recover_ready(f.binding().await,STAGE.into()).await.is_err());
    let mutation=f.core.stage_mutations().begin().unwrap();std::fs::remove_file(f.stage().join("manifest.json")).unwrap();drop(mutation);
    assert!(f.core.stage_publisher().recover_ready(f.binding().await,STAGE.into()).await.is_err());
    assert!(f.stage().join("bytes").exists());f.no_message_artifacts();f.core.shutdown().await;
}

#[tokio::test]
async fn only_actual_never_claimed_photo_ready_can_use_explicit_ready_discard() {
    let f=Fixture::new().await;let manifest=f.copy(STAGE,&f.png,true).await.unwrap();
    let binding=f.binding().await;let publisher=f.core.stage_publisher();
    // An unbound Core cannot prove actual kernel/reader closure for retirement.
    assert!(matches!(publisher.discard_ready(&binding,manifest.clone()).await,Err(Error::TargetChanged)));
    assert!(f.stage().join("bytes").exists());assert_eq!(f.count("managed_ready_receipt"),0);
    let directory=f.bind_directory().await;
    let ready=f.ready().await;
    assert!(matches!(publisher.discard_ready(&binding,manifest.clone()).await,Err(Error::Busy)));
    let (ready,range)=publisher.read_group_photo_range(ready,0,32).await.unwrap();
    assert_eq!(range,&f.png[..32]);drop(ready);
    let result=publisher.discard_ready(&binding,manifest.clone()).await.unwrap();
    let ReadyDiscard::Fresh(closed)=result else {panic!("actual unclaimed photo Ready must close");};
    closed.validate_original(&binding,&manifest,&f.stage().join("bytes")).unwrap();
    assert!(!f.stage().exists());assert_eq!(f.count("managed_stage_publication"),0);
    assert_eq!(f.count("managed_ready_receipt"),1);assert_eq!(f.count("managed_source"),0);f.no_message_artifacts();
    let db=f.core.open_db().unwrap();let version:i64=db.conn().query_row("SELECT version FROM managed_ready_receipt",[],|r|r.get(0)).unwrap();
    assert_eq!(version,1);drop(binding);f.core.shutdown().await;drop(directory);
}

#[tokio::test]
async fn actual_photo_claim_source_and_uncertain_phase_never_gain_ready_discard_authority() {
    for phase in ["claimed","consumed","uncertain"] {
        let f=Fixture::new().await;let ready=f.copy(STAGE,&f.png,true).await.unwrap();
        let directory=f.bind_directory().await;let binding=f.binding().await;
        let publisher=f.core.stage_publisher();
        if phase=="uncertain" {
            let mut proof=f.ready().await.proof;
            let mut next=ready.clone();next.phase=Phase::PhotoClaimed(PhotoIntent {attempt_id:ATTEMPT.into(),operation:PhotoOperation::Set});
            assert!(matches!(proof.publish_phase(next,|file,directory|if directory {
                Err(std::io::Error::other("synthetic directory sync fault"))
            } else {file.sync_all()}),Err(Error::Unknown)));drop(proof);
        } else {
            let claim=f.claim().await;
            assert!(matches!(publisher.discard_ready(&binding,claim.manifest().clone()).await,Err(Error::TargetChanged)));
            if phase=="consumed" {
                let source=publisher.retain_photo_claim(claim,f.core.managed_sources()).await.unwrap();
                assert!(matches!(publisher.discard_ready(&binding,source.manifest().clone()).await,Err(Error::TargetChanged)));
                assert!(matches!(publisher.discard_ready(&binding,ready.clone()).await,Err(Error::Busy)));
                drop(source);
            } else {drop(claim);}
        }
        // Even after the actual FD/read scope closes, stale Ready metadata
        // cannot undo a durable claim, retained Source or uncertain transition.
        assert!(matches!(publisher.discard_ready(&binding,ready).await,Err(Error::Integrity)),"{phase}");
        assert!(f.stage().join("bytes").exists());assert_eq!(f.count("managed_ready_receipt"),0);
        assert_eq!(f.count("managed_stage_publication"),1);
        assert_eq!(f.count("managed_source"),i64::from(phase=="consumed"));
        f.no_message_artifacts();drop(binding);f.core.shutdown().await;drop(directory);
    }
}

#[tokio::test]
async fn file_and_photo_copies_share_the_same_sixteen_slot_capacity() {
    let f=Fixture::new().await;
    for i in 1..16 {f.copy(&format!("{i:032x}"),b"file",false).await.unwrap();}
    f.copy(STAGE,&f.png,true).await.unwrap();
    let retained=f.core.stage_publisher().retain_photo_claim(f.claim().await,f.core.managed_sources()).await.unwrap();
    drop(retained);
    assert_eq!(f.count("managed_stage_publication"),16);assert_eq!(f.count("managed_source"),1);
    assert!(matches!(f.copy("ffffffffffffffffffffffffffffffff",&f.png,true).await,Err(Error::Busy)));
    assert!(matches!(f.copy("eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee",b"file",false).await,Err(Error::Busy)));
    assert_eq!(f.count("managed_stage_publication"),16);f.no_message_artifacts();f.core.shutdown().await;
}

#[tokio::test]
async fn physical_drift_before_snapshot_vetoes_source_and_retains_claimed_copy() {
    let f=Fixture::new().await;f.copy(STAGE,&f.png,true).await.unwrap();let claim=f.claim().await;
    let path=f.stage().join("bytes");let mutation=f.core.stage_mutations().begin().unwrap();
    std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(&path,b"changed synthetic managed copy").unwrap();
    std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o400)).unwrap();drop(mutation);
    assert!(matches!(f.core.stage_publisher().retain_photo_claim(claim,f.core.managed_sources()).await,Err(Error::StageChanged)));
    assert_eq!(f.count("managed_source"),0);assert!(path.exists());f.no_message_artifacts();f.core.shutdown().await;
}

#[tokio::test]
async fn unknown_full_source_commit_never_grants_exposure_or_a_new_ready() {
    let f=Fixture::new().await;f.copy(STAGE,&f.png,true).await.unwrap();let claim=f.claim().await;
    f.core.open_db().unwrap().conn().execute_batch("CREATE TABLE deferred_photo_fault(
        owner TEXT REFERENCES account(account_id) DEFERRABLE INITIALLY DEFERRED);
        CREATE TRIGGER deferred_photo_source_fault AFTER INSERT ON managed_source BEGIN
          INSERT INTO deferred_photo_fault(owner) VALUES('absent-owner'); END;").unwrap();
    assert!(matches!(f.core.stage_publisher().retain_photo_claim(claim,f.core.managed_sources()).await,Err(Error::Unknown)));
    assert!(f.core.stage_publisher().verify_group_photo_ready(f.binding().await,STAGE.into()).await.is_err());
    assert!(f.core.stage_publisher().recover_ready(f.binding().await,STAGE.into()).await.is_err());
    assert!(f.stage().join("bytes").exists());assert_eq!(f.core.managed_sources().census(),(0,0,1));
    f.no_message_artifacts();f.core.shutdown().await;
}

#[tokio::test]
async fn cold_source_restore_has_only_negative_protection_and_no_replay() {
    let f=Fixture::new().await;let manifest=f.copy(STAGE,&f.png,true).await.unwrap();
    let retained=f.core.stage_publisher().retain_photo_claim(f.claim().await,f.core.managed_sources()).await.unwrap();
    drop(retained);f.core.shutdown().await;
    let Fixture {temp,core,png:_}=f;drop(core);
    let mut config=CoreConfig::new(temp.path(),Arc::new(MemorySecretStore::new()));config.autostart=false;
    let core=Core::open(config).await.unwrap();let sources=core.managed_sources();
    assert!(sources.owner_barriers().take_dispatch(&manifest.client_id).is_err());
    assert!(sources.owner_barriers().take_retirement(0,None).unwrap().is_none());
    let binding=core.accounts().storage_binding_for("owner").await.unwrap();
    assert!(core.stage_publisher().verify_group_photo_ready(binding.retain_binding(),STAGE.into()).await.is_err());
    assert!(core.stage_publisher().recover_ready(binding,STAGE.into()).await.is_err());
    assert!(matches!(core.accounts().remove("owner").await,Err(RuntimeError::SourceInUse)));
    let db=core.open_db().unwrap();
    for table in ["managed_dispatch","outbox","managed_sent_receipt","managed_source_retirement"] {
        let count:i64=db.conn().query_row(&format!("SELECT count(*) FROM {table}"),[],|r|r.get(0)).unwrap();assert_eq!(count,0);
    }
    core.shutdown().await;
}
