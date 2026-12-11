// GPL-3.0-only. Independent one-shot actual SQL authorizer failure for Summary.
use super::*;
static DENY_SUMMARY:AtomicBool=AtomicBool::new(false);
static SEEN:AtomicBool=AtomicBool::new(false);
pub(crate) fn arm_summary_denial(){SEEN.store(false,Ordering::Release);DENY_SUMMARY.store(true,Ordering::Release);}
pub(crate) fn denial_seen()->bool{SEEN.load(Ordering::Acquire)}
pub(crate) fn before_query(db:&crate::database::Database){
    if !DENY_SUMMARY.swap(false,Ordering::AcqRel){return}
    use rusqlite::hooks::{AuthAction,AuthContext,Authorization};let once=AtomicBool::new(false);
    db.integration_closing_connection().authorizer(Some(move|c:AuthContext<'_>|{
        if matches!(c.action,AuthAction::Read{table_name:"metadata_job",..})&&!once.swap(true,Ordering::AcqRel){SEEN.store(true,Ordering::Release);Authorization::Deny}else{Authorization::Allow}
    }));
}
