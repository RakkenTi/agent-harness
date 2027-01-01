//! Write once, poll by receipt. If the application exits after submission
//! the pre-send marker requires an explicit outcome review before reuse.
use super::*;

impl Slot {
    pub fn blocked(&self) -> bool {
        self.last
            .as_ref()
            .is_some_and(|j| matches!(j.receipt, Receipt::Unknown | Receipt::Pending))
    }
    pub fn pending(&self) -> Result<&Job> {
        self.last
            .as_ref()
            .filter(|j| j.receipt == Receipt::Pending)
            .context("No upload is waiting for a status check.")
    }
    pub fn record(&mut self, job: Job) -> &'static str {
        if matches!(job.kind, Kind::Save | Kind::Publish) {
            self.saved =
                if job.kind == Kind::Save && matches!(job.receipt, Receipt::Complete { .. }) {
                    Some(job.clone())
                } else {
                    None
                };
        }
        let note = match job.receipt {
            Receipt::Unknown => "Submission started · outcome unconfirmed",
            Receipt::Pending => "Accepted by Roblox · completion pending",
            Receipt::Failed => "Roblox rejected the operation",
            Receipt::Sent => "Test announcement accepted",
            Receipt::Complete { .. } => match job.kind {
                Kind::Save => "Unpublished place version confirmed",
                Kind::Publish => "Published place version confirmed",
                _ => "Image upload confirmed",
            },
        };
        self.last = Some(job);
        note
    }
    fn draft(&self) -> Result<(&str, &str)> {
        if let Some(Job {
            kind: Kind::Save,
            digest,
            receipt: Receipt::Complete { asset, revision },
            ..
        }) = &self.saved
            && asset == &self.target.place_id
            && decimal(revision)
            && digest.len() == 64
            && digest.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Ok((revision, digest));
        }
        bail!("Save and confirm an unpublished version in this binding first.")
    }
    pub fn publish_revision(&self, confirmation: &str) -> Result<&str> {
        let (revision, _) = self.draft()?;
        ensure!(
            confirmation == format!("PUBLISH {} v{revision}", self.target.place_id),
            "Type the place and saved revision confirmation exactly."
        );
        Ok(revision)
    }
    pub fn verify_digest(&self, kind: Kind, digest: &str) -> Result<()> {
        if kind == Kind::Publish {
            ensure!(
                self.draft()?.1 == digest,
                "This file differs from the confirmed save. Review and save it as a new unpublished version first."
            );
        }
        Ok(())
    }
}

fn save_job(
    slot: &mut Slot,
    job: Job,
    save: &mut impl FnMut(&Slot, &str) -> Result<()>,
) -> Result<()> {
    let note = slot.record(job);
    save(slot, note)
}

pub(super) fn submit(
    slot: &mut Slot,
    api: &mut impl Api,
    kind: Kind,
    digest: String,
    request: wire::Request,
    mut persist: impl FnMut(&Slot, &str) -> Result<()>,
) -> Result<()> {
    ensure!(!slot.blocked(), BLOCKED);
    ensure!(
        slot.env == Environment::Development || matches!(kind, Kind::Save | Kind::Publish),
        INVALID
    );
    slot.verify_digest(kind, &digest)?;
    wire::guard(api, slot.env, &slot.target)?;
    let mut job = Job {
        kind,
        digest,
        started: now(),
        operation: None,
        receipt: Receipt::Unknown,
    };
    save_job(slot, job.clone(), &mut persist)?;
    let response = match api.send(request) {
        Ok(result) => result,
        Err(error) => {
            if error.is::<http::Rejected>() {
                job.receipt = Receipt::Failed;
                save_job(slot, job, &mut persist)?;
            }
            return Err(error);
        }
    };
    if kind == Kind::Message {
        job.receipt = Receipt::Sent;
    } else {
        job = wire::receipt(&slot.target, &job, &response)?;
    }
    save_job(slot, job, &mut persist)
}

impl Host<'_> {
    pub fn submit(
        &self,
        slot: &mut Slot,
        api: &mut impl Api,
        kind: Kind,
        digest: String,
        request: wire::Request,
    ) -> Result<Value> {
        submit(slot, api, kind, digest, request, |slot, note| {
            self.save(slot, note)
        })?;
        Ok(self.view(slot))
    }
}
