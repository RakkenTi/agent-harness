//! Credentials live only in Windows Credential Manager. A separate DPAPI
//! receipt binds the destination, account, trust grant, and operation results.
//! This collection is intentionally absent from snapshots and worker context.
use super::*;
use crate::storage::private::dpapi;
use base64::{Engine, engine::general_purpose::STANDARD};
const COLLECTION: &str = "roblox_cloud_local";
const PURPOSE: &[u8] = b"agent-harness/open-cloud/v1\n";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Slot {
    pub env: Environment,
    pub target: Target,
    pub scope: String,
    pub grant: String,
    pub binding: String,
    pub active: bool,
    pub last: Option<Job>,
    pub saved: Option<Job>,
}
impl Slot {
    fn proof(&self) -> String {
        hash(json!([self.env, self.target, self.scope, self.grant, self.binding]).to_string())
    }
    fn encode(&self) -> Result<String> {
        let data = [PURPOSE, &serde_json::to_vec(self)?].concat();
        Ok(STANDARD.encode(dpapi(&data, true)?))
    }
    fn decode(record: &Value, scope: &str, env: Environment) -> Result<Self> {
        let encoded = s(record, "sealed");
        ensure!(encoded.len() <= 32768, INVALID);
        let plain = dpapi(&STANDARD.decode(encoded)?, false)?;
        let slot: Self = serde_json::from_slice(plain.strip_prefix(PURPOSE).context(INVALID)?)?;
        ensure!(
            slot.scope == scope && slot.env == env && clean_token(&slot.binding, 64),
            INVALID
        );
        slot.target.validate()?;
        Ok(slot)
    }
}

pub(super) struct Host<'a> {
    h: &'a Harness,
    p: &'a Value,
    env: Environment,
    policy: &'static [Operation],
    scope: String,
    grant: String,
}
impl<'a> Host<'a> {
    pub fn new(
        h: &'a Harness,
        p: &'a Value,
        env: Environment,
        policy: &'static [Operation],
    ) -> Self {
        let profile = hash(h.profile().as_os_str().as_encoded_bytes());
        let scope = hash(json!([profile, p["id"], env]).to_string());
        let grant = hash(
            json!([
                scope,
                p["root"],
                p["folderId"],
                p["permission"],
                p["trustId"]
            ])
            .to_string(),
        );
        Self {
            h,
            p,
            env,
            policy,
            scope,
            grant,
        }
    }
    fn account(&self) -> String {
        format!("agent-harness/roblox/{}", self.scope)
    }
    pub fn recheck(&self) -> Result<()> {
        super::super::recheck(self.h, self.p, self.policy)?;
        Ok(())
    }
    fn record(&self) -> Result<Option<Value>> {
        self.h.write(|tx| tx.find(COLLECTION, &self.scope))
    }
    pub fn status(&self) -> Result<Value> {
        let Some(row) = self.record()? else {
            return Ok(json!({"configured":false}));
        };
        Ok(match Slot::decode(&row, &self.scope, self.env) {
            Ok(slot) => self.view(&slot),
            Err(_) => json!({"configured":true,"stale":true}),
        })
    }
    pub fn view(&self, slot: &Slot) -> Value {
        let stale = !slot.active || slot.grant != self.grant;
        json!({"configured":true,"stale":stale,"binding":slot.binding,
            "target":slot.target,"last":slot.last,"saved":slot.saved})
    }
    pub fn bound(&self, binding: Option<&str>) -> Result<Slot> {
        let slot = Slot::decode(&self.record()?.context(STALE)?, &self.scope, self.env)
            .map_err(|_| anyhow::anyhow!(STALE))?;
        ensure!(
            slot.active && slot.grant == self.grant && Some(slot.binding.as_str()) == binding,
            STALE
        );
        Ok(slot)
    }
    fn audit_row(&self, tx: &crate::store::Tx, target: &Target, note: &str) -> Result<()> {
        tx.audit(
            &json!({"project":self.p["id"]}),
            "Roblox Open Cloud",
            &format!(
                "{} · universe {} · place {} · {note}",
                self.env.title(),
                target.universe_id,
                target.place_id
            ),
        )
    }
    pub fn audit(&self, target: &Target, note: &str) -> Result<()> {
        self.h.write(|tx| self.audit_row(tx, target, note))
    }
    pub fn save(&self, slot: &Slot, note: &str) -> Result<()> {
        let sealed = slot.encode()?;
        self.h.write(|tx| {
            tx.put(
                COLLECTION,
                &json!({"id":self.scope,"project":self.p["id"],"sealed":sealed}),
            )?;
            self.audit_row(tx, &slot.target, note)
        })
    }
    fn project(&self) -> String {
        let name = s(self.p, "name");
        let label = if (1..=80).contains(&name.len())
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || " ._-".contains(c))
            && crate::secrets::redact(name) == name
        {
            name
        } else {
            "Current project"
        };
        format!("{label} · {}", self.env.title())
    }
    pub fn confirm(&self, target: &Target, title: &str, detail: &str) -> Result<()> {
        self.recheck()?;
        let summary = format!("{}\n{}\n\n{detail}", self.project(), target.review());
        if let Err(e) = super::super::confirm(title, &summary) {
            self.audit(target, &format!("{title} · cancelled"))?;
            return Err(e);
        }
        self.recheck()?;
        self.audit(target, &format!("{title} · approved"))
    }
    pub fn approve(&self, slot: &Slot, title: &str, detail: &str) -> Result<Remote<'_>> {
        self.confirm(&slot.target, title, detail)?;
        let key = credential::Key::load(&self.account(), &slot.proof())?;
        Ok(Remote { host: self, key })
    }
    pub fn configure(&self, target: Target) -> Result<Value> {
        target.validate()?;
        ensure!(
            self.record()?.is_none(),
            "Forget the existing binding before changing the destination."
        );
        let note = match self.env {
            Environment::Development => {
                "Use a dedicated PRIVATE test experience with synthetic data. Do not grant access to production."
            }
            Environment::Release => {
                "This is a PUBLIC RELEASE binding. Use a separate, narrowly scoped user-owned key for this exact experience. It can publish a new version for real players only after a separate review."
            }
        };
        self.confirm(&target,"Bind Roblox Open Cloud",
            &format!("{note}\n\nStore a key in Windows Credential Manager for this destination? This step has no network access. Each request requires another confirmation."))?;
        let key = credential::prompt(&format!("{} · place {}", self.env.title(), target.place_id))?;
        self.recheck()?;
        let mut slot = Slot {
            env: self.env,
            target,
            scope: self.scope.clone(),
            grant: self.grant.clone(),
            binding: id(),
            active: false,
            last: None,
            saved: None,
        };
        // A failed or interrupted setup still leaves a removable local record.
        self.save(&slot, "Preparing local binding")?;
        self.recheck()?;
        key.store(&self.account(), &slot.proof())?;
        slot.active = true;
        self.save(&slot, "Key stored locally · connection unverified")?;
        Ok(self.view(&slot))
    }
    pub fn forget(&self, binding: Option<&str>) -> Result<Value> {
        let row = self.record()?.context(STALE)?;
        let note = "Remove this account’s local key, binding and operation tracking? This does not revoke the key at Roblox or stop an upload. Check any pending result in Creator Dashboard.";
        if let Ok(slot) = Slot::decode(&row, &self.scope, self.env) {
            ensure!(Some(slot.binding.as_str()) == binding, STALE);
            self.confirm(&slot.target, "Forget Open Cloud binding", note)?;
        } else {
            ensure!(binding.is_none(), STALE);
            super::super::confirm(
                "Forget unreadable Open Cloud binding",
                &format!("{}\n\n{note}", self.project()),
            )?;
        }
        self.recheck()?;
        credential::Key::forget(&self.account())?;
        self.h.write(|tx| {
            tx.remove(COLLECTION, &self.scope)?;
            tx.audit(
                &json!({"project":self.p["id"]}),
                "Roblox Open Cloud",
                &format!("{} · local key and binding removed", self.env.title()),
            )
        })?;
        Ok(json!({"configured":false}))
    }
}
