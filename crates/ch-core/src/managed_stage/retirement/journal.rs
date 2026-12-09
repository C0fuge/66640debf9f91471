//! Bounded DB-only exact lineage. None of these rows supplies physical facts.
use super::{Error,Result,ReadyDiscard,proof_error};
use crate::{managed_stage::{PublicationIdentity,manifest::{Manifest,hex}},runtime::{AccountStorageBinding,HostStorageView,ExclusiveProof}};
use rusqlite::{Connection,OptionalExtension,params};
use sha2::{Digest,Sha256};
use std::path::Path;

pub(super) fn history(tx:&Connection,issuer:&HostStorageView,owner:&AccountStorageBinding,m:&Manifest,path:&Path)->Result<Option<ReadyDiscard>> {
    issuer.check_in(tx,&owner.observation()).map_err(|_|Error::TargetChanged)?;
    // The actual writer is exclusive: an older live journal cannot belong to
    // another currently progressing retirement here. Do not leave its global
    // reference fence silently active. This negative refusal triggers the real
    // critical-failure control; locked cold startup alone may retain it safely.
    let pending:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM managed_ready_retirement LIMIT 1) OR EXISTS(SELECT 1 FROM managed_source_retirement LIMIT 1)",[],|r|r.get(0))
        .map_err(|_|Error::Storage)?;
    if pending {return Err(Error::Unknown);}
    let account=owner.owner();
    if account.account_id!=m.scope.account || account.plugin_id!=m.scope.plugin || account.created_at!=m.scope.account_created {
        return Err(Error::TargetChanged);
    }
    let receipt=tx.query_row("SELECT stage_id,client_id,account_id,plugin_id,account_created_at,path,byte_sha256,
        identity_digest,birth_nonce,retirement_nonce,version,created_at,settled_at FROM managed_ready_receipt
        WHERE stage_id=?1 OR client_id=?2 OR path=?3 LIMIT 1",params![m.stage_id,m.client_id,path.to_str()],|r| {
            Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,i64>(4)?,
                r.get::<_,String>(5)?,r.get::<_,String>(6)?,r.get::<_,String>(7)?,r.get::<_,String>(8)?,r.get::<_,String>(9)?,
                r.get::<_,i64>(10)?,r.get::<_,i64>(11)?,r.get::<_,i64>(12)?))
        }).optional().map_err(|_|Error::Storage)?;
    if let Some((stage,client,account,plugin,birth,stored,sha,digest,bn,rn,version,created,settled))=receipt {
        if stage!=m.stage_id || client!=m.client_id || account!=m.scope.account || plugin!=m.scope.plugin
            || birth!=m.scope.account_created || Path::new(&stored)!=path || sha!=m.sha256 || !hex(&digest,64)
            || !hex(&bn,32) || !hex(&rn,32) || version!=1 || created<0 || settled<created {return Err(Error::Integrity);}
        return Ok(Some(ReadyDiscard::Historical));
    }
    // Retained work is never resumed using its phase. Read only bounded identity
    // text, and return unknown without opening the current or an old stage.
    let identity=tx.query_row("SELECT CASE WHEN length(CAST(identity_json AS BLOB))<=65536 THEN identity_json END
        FROM managed_ready_retained WHERE stage_id=?1 OR client_id=?2 OR path=?3 LIMIT 1",
        params![m.stage_id,m.client_id,path.to_str()],|r|r.get::<_,Option<String>>(0)).optional().map_err(|_|Error::Storage)?;
    if let Some(identity)=identity {
        let identity=PublicationIdentity::from_persisted_json(&identity.ok_or(Error::Integrity)?)?;
        if identity.manifest()!=m || identity.path()!=path {return Err(Error::Integrity);}
        return Ok(Some(ReadyDiscard::Retained));
    }
    Ok(None)
}

pub(super) struct Journal {stage:String,nonce:String,birth:String,json:String,created:i64,identity:PublicationIdentity}
impl Journal {
    pub(super) fn intent(tx:&Connection,issuer:&HostStorageView,owner:&AccountStorageBinding,
        stopped:&tokio_util::sync::CancellationToken,identity:PublicationIdentity,nonce:String)->Result<Self> {
        super::super::publisher::check_unadmitted(tx,issuer,&owner.observation(),stopped,&identity,true)?;
        super::super::publisher::check_indexed_veto(tx,&identity)?;
        let coverage=ch_db::managed_reference_coverage(tx).map_err(|_|Error::Storage)?;
        if !coverage.complete || coverage.dirty || coverage.blocked {return Err(Error::Busy);}
        // Preserve ORIGINAL persisted JSON bytes, including its namespace, for
        // both exact lineage and the immutable receipt digest. Do not hash a
        // freshly serialized caller manifest or erase original namespace data.
        let (birth,json):(String,String)=tx.query_row("SELECT nonce,identity_json FROM managed_stage_publication
            WHERE stage_id=?1 AND source_id IS NULL",[&identity.manifest().stage_id],|r|Ok((r.get(0)?,r.get(1)?))).map_err(|_|Error::Storage)?;
        if !hex(&birth,32) || !hex(&nonce,32) || PublicationIdentity::from_persisted_json(&json)?!=identity {return Err(Error::Integrity);}
        let created=ch_db::now_millis();let m=identity.manifest();
        tx.execute("INSERT INTO managed_ready_retirement(stage_id,nonce,birth_nonce,client_id,account_id,plugin_id,
            account_created_at,path,version,identity_json,phase,created_at,updated_at)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8,1,?9,'intent',?10,?10)",
            params![m.stage_id,nonce,birth,m.client_id,m.scope.account,m.scope.plugin,m.scope.account_created,
                identity.path().to_str(),json,created]).map_err(|_|Error::Storage)?;
        issuer.check_in(tx,&owner.observation()).map_err(|_|Error::TargetChanged)?;
        if stopped.is_cancelled() {return Err(Error::Cancelled);}
        Ok(Self {stage:m.stage_id.clone(),nonce,birth,json,created,identity})
    }
    pub(super) fn advance(&self,writer:&ExclusiveProof<'_>,before:&str,after:&str)->Result<()> {
        writer.with_transaction(|scope|->Result<()> {
            let tx=scope.transaction();
            let changed=tx.execute("UPDATE managed_ready_retirement SET phase=?6,updated_at=max(updated_at,?7)
                WHERE stage_id=?1 AND nonce=?2 AND birth_nonce=?3 AND identity_json=?4 AND phase=?5",
                params![self.stage,self.nonce,self.birth,self.json,before,after,ch_db::now_millis()]).map_err(|_|Error::Storage)?;
            if changed!=1 {return Err(Error::Integrity);}
            let exact:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM managed_ready_retirement
                WHERE stage_id=?1 AND nonce=?2 AND birth_nonce=?3 AND identity_json=?4 AND phase=?5)",
                params![self.stage,self.nonce,self.birth,self.json,after],|r|r.get(0)).map_err(|_|Error::Storage)?;
            if !exact {return Err(Error::Integrity);}Ok(())
        }).map_err(proof_error)?
    }
    pub(super) fn compact(&self,writer:&ExclusiveProof<'_>,closed:&super::files::ClosedReadyOutcome)->Result<()> {
        if closed.footprint().manifest!=*self.identity.manifest() {return Err(Error::StageChanged);}
        closed.check_absent()?;
        let digest=format!("{:x}",Sha256::digest(self.json.as_bytes()));
        writer.with_transaction(|scope|->Result<()> {
            let tx=scope.transaction();let m=self.identity.manifest();
            tx.execute("INSERT INTO managed_ready_receipt(stage_id,birth_nonce,retirement_nonce,client_id,account_id,
                plugin_id,account_created_at,path,version,byte_sha256,identity_digest,created_at,settled_at)
                VALUES(?1,?2,?3,?4,?5,?6,?7,?8,1,?9,?10,?11,max(?11,?12))",
                params![self.stage,self.birth,self.nonce,m.client_id,m.scope.account,m.scope.plugin,m.scope.account_created,
                    self.identity.path().to_str(),m.sha256,digest,self.created,ch_db::now_millis()]).map_err(|_|Error::Storage)?;
            let receipt:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM managed_ready_receipt
                WHERE stage_id=?1 AND birth_nonce=?2 AND retirement_nonce=?3 AND identity_digest=?4)",
                params![self.stage,self.birth,self.nonce,digest],|r|r.get(0)).map_err(|_|Error::Storage)?;
            if !receipt {return Err(Error::Integrity);}
            let deleted=tx.execute("DELETE FROM managed_ready_retirement WHERE stage_id=?1 AND nonce=?2 AND birth_nonce=?3
                AND identity_json=?4 AND phase='stage_absent'",params![self.stage,self.nonce,self.birth,self.json]).map_err(|_|Error::Storage)?;
            if deleted!=1 {return Err(Error::Integrity);}
            let deleted=tx.execute("DELETE FROM managed_stage_publication WHERE stage_id=?1 AND nonce=?2
                AND identity_json=?3 AND source_id IS NULL",params![self.stage,self.birth,self.json]).map_err(|_|Error::Storage)?;
            if deleted!=1 {return Err(Error::Integrity);}
            Ok(())
        }).map_err(proof_error)?
    }
    pub(super) fn retain(&self,writer:&ExclusiveProof<'_>)->Result<()> {
        writer.with_transaction(|scope|->Result<()> {
            let tx=scope.transaction();
            let inserted=tx.execute("INSERT INTO managed_ready_retained(stage_id,retirement_nonce,birth_nonce,client_id,
                account_id,plugin_id,account_created_at,path,version,identity_json,last_phase,created_at,updated_at,retained_at)
                SELECT stage_id,nonce,birth_nonce,client_id,account_id,plugin_id,account_created_at,path,version,
                identity_json,phase,created_at,updated_at,max(?5,created_at,updated_at)
                FROM managed_ready_retirement WHERE stage_id=?1 AND nonce=?2 AND birth_nonce=?3 AND identity_json=?4",
                params![self.stage,self.nonce,self.birth,self.json,ch_db::now_millis()]).map_err(|_|Error::Storage)?;
            if inserted!=1 {return Err(Error::Integrity);}
            let deleted=tx.execute("DELETE FROM managed_ready_retirement AS j WHERE stage_id=?1 AND nonce=?2
                AND birth_nonce=?3 AND identity_json=?4 AND EXISTS(SELECT 1 FROM managed_ready_retained h
                  WHERE h.stage_id=j.stage_id AND h.retirement_nonce=j.nonce AND h.birth_nonce=j.birth_nonce
                    AND h.identity_json=j.identity_json AND h.last_phase=j.phase AND h.created_at=j.created_at
                    AND h.updated_at=j.updated_at)",params![self.stage,self.nonce,self.birth,self.json]).map_err(|_|Error::Storage)?;
            if deleted!=1 {return Err(Error::Integrity);}
            Ok(())
        }).map_err(proof_error)?
    }
}
