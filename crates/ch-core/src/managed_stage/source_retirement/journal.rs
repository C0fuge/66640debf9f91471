//! Exact SQL lineage only; no phase can synthesize physical or native closure.
use super::*;
use rusqlite::{Connection,OptionalExtension,params};
pub(super) struct Journal {source:i64,nonce:String,birth:String,json:String,identity:super::super::StageIdentity}
impl Journal {
    pub(super) fn intent(tx:&Connection,original:&NativeRetirement,revision:i64,nonce:String)->Result<Self> {
        if !original.current() {return Err(Error::TargetChanged);}
        let native=original.native().map_err(|_|Error::Integrity)?;let m=original.identity().manifest();
        let pending:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM managed_ready_retirement LIMIT 1)
            OR EXISTS(SELECT 1 FROM managed_source_retirement LIMIT 1)",[],|r|r.get(0)).map_err(|_|Error::Storage)?;
        if pending {return Err(Error::Unknown);}
        let current:i64=tx.query_row("SELECT revision FROM managed_ref_clock WHERE singleton=1",[],|r|r.get(0)).map_err(|_|Error::Storage)?;
        if current!=revision {return Err(Error::Busy);}
        let json=original.identity().to_persisted_json()?;
        let raw:Option<Option<String>>=tx.query_row("SELECT CASE WHEN length(CAST(b.identity_json AS BLOB))<=65536 THEN json_array(b.nonce,b.identity_json) END
            FROM managed_source s JOIN managed_stage_publication b ON b.source_id=s.id
            JOIN managed_dispatch d ON d.id=s.settled_dispatch_id AND d.source_id=s.id JOIN managed_producer p ON p.id=d.producer_id
            JOIN managed_sent_receipt h ON h.source_id=s.id AND h.client_id=s.client_id
            JOIN account a ON a.account_id=s.account_id
            WHERE s.id=?1 AND s.stage_id=?2 AND s.client_id=?3 AND s.account_id=?4 AND s.plugin_id=?5 AND s.account_created_at=?6
            AND s.chat_id=?7 AND s.topic_id IS ?8 AND s.path=?9 AND s.fingerprint_json=?10 AND s.state='retained'
            AND b.stage_id=s.stage_id AND b.client_id=s.client_id AND b.path=s.path AND b.account_id=s.account_id
            AND b.plugin_id=s.plugin_id AND b.account_created_at=s.account_created_at
            AND d.id=?11 AND d.nonce=?12 AND d.state='positive' AND d.source_release='on_success' AND p.nonce=?13
            AND d.client_id=s.client_id AND d.params_json=s.intent_json AND d.source_fingerprint=s.fingerprint_json
            AND d.response_digest=?14 AND h.stage_id=s.stage_id AND h.birth_nonce=b.nonce AND h.dispatch_id=d.id
            AND h.dispatch_nonce=d.nonce AND h.producer_nonce=p.nonce AND h.outbox_id=d.outbox_id
            AND h.params_json=d.params_json AND h.result_ids_json=d.result_ids_json AND h.response_digest=d.response_digest
            AND h.fingerprint_json=s.fingerprint_json AND h.path=s.path AND h.account_id=s.account_id
            AND h.plugin_id=s.plugin_id AND h.account_created_at=s.account_created_at AND h.chat_id=s.chat_id AND h.topic_id IS s.topic_id
            AND a.plugin_id=s.plugin_id AND a.created_at=s.account_created_at
            AND (SELECT count(*) FROM managed_dispatch WHERE source_id=s.id)=1
            AND NOT EXISTS(SELECT 1 FROM managed_retirement WHERE source_id=s.id)
            AND NOT EXISTS(SELECT 1 FROM managed_source_retained WHERE source_id=s.id)",
            params![original.id(),m.stage_id,m.client_id,m.scope.account,m.scope.plugin,m.scope.account_created,m.scope.chat,m.scope.topic,
                original.identity().path().to_str(),json,native.dispatch(),native.dispatch_nonce(),native.producer_nonce(),native.response_digest()],|r|r.get(0))
            .optional().map_err(|_|Error::Storage)?;
        let values:serde_json::Value=serde_json::from_str(&raw.flatten().ok_or(Error::Busy)?).map_err(|_|Error::Busy)?;
        let birth=values[0].as_str().ok_or(Error::Busy)?.to_owned();
        let publication=super::super::PublicationIdentity::from_persisted_json(values[1].as_str().ok_or(Error::Busy)?)?;
        if super::super::PublicationIdentity::from_source(original.identity())?!=publication {return Err(Error::Busy);}
        let evidence=serde_json::to_string(native.canonical().ok_or(Error::Busy)?).map_err(|_|Error::Integrity)?;
        if evidence.len()>1_048_576 {return Err(Error::Busy);}
        refs::detach(tx,original)?;
        let inserted=tx.execute("INSERT INTO managed_source_retirement(source_id,stage_id,nonce,birth_nonce,client_id,dispatch_id,dispatch_nonce,
            producer_nonce,account_id,plugin_id,account_created_at,chat_id,topic_id,path,fingerprint_json,canonical_evidence_json,response_digest,created_at,updated_at)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?18)",
            params![original.id(),m.stage_id,nonce,birth,m.client_id,native.dispatch(),native.dispatch_nonce(),native.producer_nonce(),m.scope.account,
                m.scope.plugin,m.scope.account_created,m.scope.chat,m.scope.topic,original.identity().path().to_str(),json,evidence,native.response_digest(),ch_db::now_millis()])
            .map_err(|_|Error::Storage)?;
        if inserted!=1 || !original.current() {return Err(Error::TargetChanged);}
        Ok(Self {source:original.id(),nonce,birth,json,identity:original.identity().clone()})
    }
    pub(super) fn require_original(&self,proof:&VerifiedStageBinding)->Result<()> {
        if !matches!(proof.manifest().phase,Phase::Consumed(_)) || super::super::StageIdentity::capture(proof)?!=self.identity {return Err(Error::StageChanged);}Ok(())
    }
    pub(super) fn advance(&self,writer:&ExclusiveProof<'_>,before:&str,after:&str)->Result<()> {
        writer.with_transaction(|scope|->Result<()> {
            let changed=scope.transaction().execute("UPDATE managed_source_retirement SET phase=?6,updated_at=max(updated_at,?7)
                WHERE source_id=?1 AND nonce=?2 AND birth_nonce=?3 AND fingerprint_json=?4 AND phase=?5",
                params![self.source,self.nonce,self.birth,self.json,before,after,ch_db::now_millis()]).map_err(|_|Error::Storage)?;
            if changed!=1 {return Err(Error::Unknown);}Ok(())
        }).map_err(proof_error)?
    }
    pub(super) fn retain(&self,writer:&ExclusiveProof<'_>)->Result<()> {
        writer.with_transaction(|scope|->Result<()> {
            let tx=scope.transaction();
            let inserted=tx.execute("INSERT INTO managed_source_retained(source_id,stage_id,nonce,birth_nonce,client_id,dispatch_id,dispatch_nonce,producer_nonce,
                account_id,plugin_id,account_created_at,chat_id,topic_id,path,version,fingerprint_json,canonical_evidence_json,response_digest,created_at,updated_at,last_phase,retained_at)
                SELECT source_id,stage_id,nonce,birth_nonce,client_id,dispatch_id,dispatch_nonce,producer_nonce,account_id,plugin_id,account_created_at,chat_id,topic_id,path,
                version,fingerprint_json,canonical_evidence_json,response_digest,created_at,updated_at,phase,max(?5,created_at,updated_at)
                FROM managed_source_retirement WHERE source_id=?1 AND nonce=?2 AND birth_nonce=?3 AND fingerprint_json=?4",
                params![self.source,self.nonce,self.birth,self.json,ch_db::now_millis()]).map_err(|_|Error::Storage)?;
            if inserted!=1 {return Err(Error::Unknown);}
            if tx.execute("DELETE FROM managed_source_retirement WHERE source_id=?1 AND nonce=?2 AND birth_nonce=?3 AND fingerprint_json=?4",
                params![self.source,self.nonce,self.birth,self.json]).map_err(|_|Error::Storage)?!=1 {return Err(Error::Unknown);}Ok(())
        }).map_err(proof_error)?
    }
    pub(super) fn compact(&self,writer:&ExclusiveProof<'_>,original:&NativeRetirement,closed:&files::ClosedSourceOutcome)->Result<()> {
        if !closed.matches(&self.identity) || !original.current() {return Err(Error::TargetChanged);}
        closed.check_absent()?;
        writer.with_transaction(|scope|->Result<()> {
            let tx=scope.transaction();if !original.current() {return Err(Error::TargetChanged);}
            let exact:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM managed_source_retirement j JOIN managed_source s ON s.id=j.source_id
                WHERE j.source_id=?1 AND j.nonce=?2 AND j.birth_nonce=?3 AND j.fingerprint_json=?4 AND j.phase='stage_absent'
                AND s.fingerprint_json=j.fingerprint_json AND NOT EXISTS(SELECT 1 FROM managed_source_retained WHERE source_id=s.id)
                AND NOT EXISTS(SELECT 1 FROM managed_ref WHERE source_id=s.id OR path=s.path))",
                params![self.source,self.nonce,self.birth,self.json],|r|r.get(0)).map_err(|_|Error::Storage)?;
            if !exact {return Err(Error::Unknown);}
            if tx.execute("DELETE FROM managed_stage_publication WHERE source_id=?1 AND nonce=?2",params![self.source,self.birth]).map_err(|_|Error::Storage)?!=1 {return Err(Error::Unknown);}
            if tx.execute("DELETE FROM managed_source WHERE id=?1 AND fingerprint_json=?2",params![self.source,self.json]).map_err(|_|Error::Storage)?!=1 {return Err(Error::Unknown);}
            if tx.execute("DELETE FROM managed_source_retirement WHERE source_id=?1 AND nonce=?2 AND phase='stage_absent'",params![self.source,self.nonce]).map_err(|_|Error::Storage)?!=1 {return Err(Error::Unknown);}
            let native=original.native().map_err(|_|Error::Integrity)?;
            tx.execute("DELETE FROM managed_producer WHERE nonce=?1 AND NOT EXISTS(SELECT 1 FROM managed_dispatch d WHERE d.producer_id=managed_producer.id)",
                [native.producer_nonce()]).map_err(|_|Error::Storage)?;
            if !original.current() {return Err(Error::TargetChanged);}Ok(())
        }).map_err(proof_error)?
    }
}
