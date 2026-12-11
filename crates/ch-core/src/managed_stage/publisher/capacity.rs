//! Conservative named+logical resource capacity. Missing never means freed.
use super::*;
use crate::managed_stage::{PublicationIdentity,StageIdentity,catalog::quota::Snapshot};
use rusqlite::{OptionalExtension,params};
impl StagePublisher {
    /// A transient negative observation only, not a reservation or copy permit.
    /// Actual copying repeats it under its own real counted allocation lifetime.
    pub async fn check_capacity(&self,binding:&AccountStorageBinding,size:u64)->Result<()> {
        if !self.issuer.current(&binding.observation()) {return Err(Error::TargetChanged);}
        self.protection.check(binding)?;
        let owner=binding.retain_binding();let publisher=self.clone();
        self.jobs.run(move|| {
            let _allocation=publisher.allocations.try_lock().map_err(|_|Error::Busy)?;
            let _readers=owner.stage_mutations()?.read_scope()?;
            publisher.capacity_owned(&owner,size)
        }).await.map_err(|_|Error::Busy)?
    }
    pub(in crate::managed_stage) fn capacity_owned(&self,owner:&AccountStorageBinding,size:u64)->Result<()> {
        if size>super::super::MAX_BYTES {return Err(Error::TooLarge);}
        if self.jobs.stopped().is_cancelled() || !self.issuer.current(&owner.observation()) {return Err(Error::TargetChanged);}
        self.protection.check(owner)?;
        let catalog=owner.stage_mutations()?.catalog.clone();let snapshot=catalog.quota_snapshot()?;
        let observed=owner.observation();let issuer=self.issuer.clone();let stopped=self.jobs.stopped();
        let result=tokio::runtime::Handle::current().block_on(self.proofs.with_transaction(move|scope|->Result<Snapshot> {
            let tx=scope.transaction();issuer.check_in(tx,&observed).map_err(|_|Error::TargetChanged)?;
            if stopped.is_cancelled() {return Err(Error::Cancelled);}
            let uncertain:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM managed_ready_retirement LIMIT 1)
                OR EXISTS(SELECT 1 FROM managed_ready_retained LIMIT 1)
                OR EXISTS(SELECT 1 FROM managed_source_retirement LIMIT 1)
                OR EXISTS(SELECT 1 FROM managed_source_retained LIMIT 1)
                OR EXISTS(SELECT 1 FROM managed_source s LEFT JOIN managed_stage_publication b ON b.source_id=s.id
                    WHERE b.source_id IS NULL LIMIT 1)",[],|r|r.get(0)).map_err(|_|Error::Storage)?;
            if uncertain {return Err(Error::Busy);}
            let mut statement=tx.prepare_cached("SELECT CASE WHEN length(CAST(identity_json AS BLOB))<=65536
                AND length(stage_id)=32 AND length(client_id)=32 AND length(CAST(account_id AS BLOB))<=256
                AND length(CAST(plugin_id AS BLOB))<=256 AND length(CAST(path AS BLOB))<=4096
                THEN json_array(stage_id,client_id,account_id,plugin_id,account_created_at,path,identity_json,source_id) END
                FROM managed_stage_publication ORDER BY stage_id LIMIT 257").map_err(|_|Error::Storage)?;
            let mut query=statement.query([]).map_err(|_|Error::Storage)?;let mut bytes=0;let mut count=0;
            while let Some(row)=query.next().map_err(|_|Error::Storage)? {
                count+=1;if count>256 {return Err(Error::Busy);}
                let raw:Option<String>=row.get(0).map_err(|_|Error::Busy)?;let raw=raw.ok_or(Error::Busy)?;
                let values:serde_json::Value=serde_json::from_str(&raw).map_err(|_|Error::Busy)?;
                let string=|i:usize|values[i].as_str().ok_or(Error::Busy);
                let json=string(6)?;bytes+=json.len();if bytes>1_048_576 {return Err(Error::Busy);}
                let identity=PublicationIdentity::from_persisted_json(json).map_err(|_|Error::Busy)?;let m=identity.manifest();
                if m.stage_id!=string(0)? || m.client_id!=string(1)? || m.scope.account!=string(2)?
                    || m.scope.plugin!=string(3)? || Some(m.scope.account_created)!=values[4].as_i64()
                    || identity.path().to_str()!=Some(string(5)?)
                    || snapshot.charges.iter().filter(|charge|identity.matches_capacity(charge)).count()!=1
                {return Err(Error::Busy);}
                let account=ch_db::get_account(tx,&m.scope.account).map_err(|_|Error::Storage)?.ok_or(Error::Busy)?;
                if account.plugin_id!=m.scope.plugin || account.created_at!=m.scope.account_created {return Err(Error::Busy);}
                if let Some(source)=values[7].as_i64() {
                    let raw:Option<String>=tx.query_row("SELECT CASE WHEN length(CAST(fingerprint_json AS BLOB))<=65536
                        AND length(CAST(intent_json AS BLOB))<=65536 THEN json_array(fingerprint_json,intent_json) END
                        FROM managed_source WHERE id=?1 AND stage_id=?2 AND client_id=?3 AND account_id=?4
                        AND plugin_id=?5 AND account_created_at=?6 AND path=?7 AND chat_id=?8 AND topic_id IS ?9 AND state='retained'",
                        params![source,m.stage_id,m.client_id,m.scope.account,m.scope.plugin,m.scope.account_created,
                            identity.path().to_str(),m.scope.chat,m.scope.topic],|r|r.get(0)).optional().map_err(|_|Error::Storage)?.flatten();
                    let values:serde_json::Value=serde_json::from_str(&raw.ok_or(Error::Busy)?).map_err(|_|Error::Busy)?;
                    let source_id=source;
                    let source=StageIdentity::from_persisted_json(values[0].as_str().ok_or(Error::Busy)?).map_err(|_|Error::Busy)?;
                    if PublicationIdentity::from_source(&source).map_err(|_|Error::Busy)?!=identity {return Err(Error::Busy);}
                    source.check_source_intent(values[1].as_str().ok_or(Error::Busy)?).map_err(|_|Error::Busy)?;
                    if source.manifest().is_group_photo() {
                        super::super::photo::check_retained_source(tx,&source,source_id)?;
                    }
                } else if !values[7].is_null() {return Err(Error::Busy);}
            }
            issuer.check_in(tx,&observed).map_err(|_|Error::TargetChanged)?;
            if stopped.is_cancelled() {return Err(Error::Cancelled);}
            Ok(snapshot)
        }));
        let snapshot=match result {Ok(result)=>result?,Err(ManagedProofError::Busy)=>return Err(Error::Busy),
            Err(ManagedProofError::Closed)=>return Err(Error::Cancelled),Err(_)=>return Err(Error::Storage)};
        catalog.check_quota_epoch(&snapshot)?;
        let mut total=0u64;let mut account=0u64;
        for charge in &snapshot.charges {
            total=total.checked_add(charge.manifest.size).ok_or(Error::Busy)?;
            if charge.path.parent().and_then(|p|p.parent())==Some(owner.uploads().as_path()) {
                account=account.checked_add(charge.manifest.size).ok_or(Error::Busy)?;
            }
        }
        if snapshot.charges.len()>=16 || size>(8u64<<30).saturating_sub(total) || size>(4u64<<30).saturating_sub(account) {
            return Err(Error::Busy);
        }
        if self.jobs.stopped().is_cancelled() || !self.issuer.current(&owner.observation()) {return Err(Error::TargetChanged);}
        self.protection.check(owner)
    }
}
