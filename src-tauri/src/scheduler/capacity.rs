//! A model catalog can change during a long tray session. Reconsider only
//! explicit capability holds. A policy block or a rejected review stays blocked.
use super::*;
mod headroom;
pub(crate) use headroom::Headroom;

impl Harness {
    pub(crate) fn wake_available(&self, project: &str, status: &Value) -> Result<usize> {
        if !yes(status, "authenticated")
            || !yes(status, "supported")
            || !status["available"]
                .as_array()
                .is_some_and(|v| v.iter().any(|name| name == codex::MODEL))
        {
            return Ok(0);
        }
        self.write(|tx|{
            let Some(p)=tx.find("projects",project)?else{return Ok(0);};
            let g=tx.get("settings","global")?;
            let mut count=0;
            let mut pending=tx.0.prepare_cached("SELECT body FROM records WHERE collection='tasks' AND project=? AND json_extract(body,'$.status')='blocked' AND json_type(body,'$.nativeMissing')='text'")?;
            let tasks=pending.query_map([project],|r|r.get::<_,Value>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
            drop(pending);
            for mut task in tasks{
                if !matches!(s(&task,"nativeMissing"),"astra"|"persistent"|"ultra"){continue;}
                if task["nativeMissing"]=="ultra"&&!yes(status,"ultra"){continue;}
                if task["resolvedMode"]=="persistent"&&!yes(status,"persistent"){continue;}
                let mut run=tx.get("runs",s(&task,"run"))?;
                if run["hubSession"].is_string()||run["permission"]!=p["permission"]||run["commit"].is_string()||
                    !matches!(s(&run,"status"),"blocked"|"working"|"queued"|"verifying"){continue;}
                let auto=crate::background::limits::proactive(&run);
                // Restart preferences were applied in recover(). A capacity change
                // in this session is independent of those preferences.
                if auto&&(yes(&g,"pauseProactive")||crate::background::goals::valid(tx,&p,&run).is_err()){continue;}
                task["status"]=json!("queued");
                task["nativeMissing"]=Value::Null;
                task["reason"]=json!("Native Astra capability restored. Retrying the same selection.");
                task["retryAt"]=Value::Null;
                tx.put("tasks",&task)?;
                queue::aggregate(tx,&mut run)?;
                plan::checkpoint(tx,&run)?;
                tx.audit(&task,"Capability restored",s(&task,"reason"))?;
                count+=1;
            }
            Ok(count)
        })
    }
    pub(crate) fn waiting_projects(&self) -> Result<Vec<(String, String)>> {
        self.write(|tx|{
            let mut pending=tx.0.prepare_cached("SELECT DISTINCT project,json_extract(body,'$.nativeMissing') FROM records WHERE collection='tasks' AND json_extract(body,'$.status')='blocked' AND json_type(body,'$.nativeMissing')='text'")?;
            Ok(pending.query_map([],|r|Ok((r.get(0)?,r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }
}
#[cfg(test)]
mod tests;
