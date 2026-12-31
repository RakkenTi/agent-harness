//! Resolve identities before consent and reserve again at the execution boundary.
//! Never execute a different provider under a previous consent dialog.
use super::*;
use crate::{
    provider_host,
    providers::{self, Decision, Outcome, Selection},
};

// Bind the approved route to a concrete adapter before displaying consent.
// Disabled routing keeps the existing CLI configuration. An explicit lane
// must never inherit the CLI or another provider just because it is unknown.
#[derive(Debug, PartialEq)]
enum Adapter {
    Configured,
    Astra { lane: String, effort: &'static str },
    Local,
}
impl Adapter {
    fn resolve(lane: &str, capability: &str) -> Result<Self> {
        if lane == "local-gguf" {
            ensure!(
                capability == "text",
                "Local inference supports isolated text proposals only."
            );
            return Ok(Self::Local);
        }
        let effort = if lane == "native" {
            provider_host::PORTABLE_NATIVE_EFFORT
        } else {
            providers::astra_effort(lane).context(
                "This provider has no approved desktop adapter. Review the provider order.",
            )?
        };
        Ok(Self::Astra {
            lane: lane.into(),
            effort,
        })
    }
    fn lane(&self) -> Option<&str> {
        match self {
            Self::Configured => None,
            Self::Astra { lane, .. } => Some(lane),
            Self::Local => Some("local-gguf"),
        }
    }
}

pub(super) struct Target {
    run: Value,
    task: Value,
    job: Option<providers::Job>,
    adapter: Adapter,
    capability: String,
    pub(super) wait: Option<Value>,
}

#[derive(Debug)]
pub(super) struct QuotaPause(pub Value);
impl std::fmt::Display for QuotaPause {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Provider capacity was exhausted before dispatch. Check the saved worker.")
    }
}
impl std::error::Error for QuotaPause {}

// The preview never reserves or writes usage. Derive a wait only from
// current, typed native evidence for a lane actually visited by the router.
fn quota_wait(preview: &Value, offers: &[providers::Evidence], at: i64) -> Option<Value> {
    if preview["lane"].is_string() {
        return None;
    }
    for check in preview["checks"].as_array()? {
        let Some(e) = offers.iter().find(|e| check["lane"] == e.lane) else {
            continue;
        };
        if e.observed_at <= 0 || e.observed_at > at || e.valid_until <= at {
            continue;
        }
        let kind = if check["status"] == "skipped"
            && check["reason"] == "Confirmed quota exhaustion"
            && e.status == providers::Availability::Exhausted
            && (e.lane == "native" || providers::astra_effort(&e.lane).is_some())
        {
            "subscription"
        } else if check["status"] == "paused"
            && check["reason"] == "Insufficient verified credits after reservations"
            && e.coverage_enforced
            && !e.pool.is_empty()
            && e.balance_micros.is_some()
        {
            "credits"
        } else {
            continue;
        };
        return Some(
            json!({"kind":kind,"since":at,"lane":e.lane,"revision":preview["revision"],
            "pool":e.pool,"balance":e.balance_micros,"resetAt":e.reset_at.filter(|t|*t>at)}),
        );
    }
    None
}
impl Target {
    pub(super) fn new(
        host: &Host,
        project: &str,
        key: &str,
        slot: usize,
        choice: Option<&Selection>,
        edit: bool,
    ) -> Reply<Self> {
        let run = json!({"id":key,"project":project,"options":{"provider":choice}});
        let task = json!({"role":if edit{"implementer"}else{"assistant"},"number":slot+1});
        let capability = if edit { "text" } else { "tools" }.to_owned();
        let job = providers::job(
            &host.desk()?.db,
            &id(),
            &run,
            &task,
            vec![capability.clone()],
        )
        .map_err(failure)?;
        Ok(Self {
            run,
            task,
            job,
            adapter: Adapter::Configured,
            capability,
            wait: None,
        })
    }
    pub(super) fn label(&self) -> String {
        match &self.adapter {
            Adapter::Local => "Local GGUF · offline text".into(),
            Adapter::Astra { effort, .. } => format!("ChatGPT · GPT-6.3 Astra · {effort}"),
            Adapter::Configured => "Codex · existing CLI settings".into(),
        }
    }
    pub(super) fn uses_cli(&self) -> bool {
        self.adapter != Adapter::Local
    }
    pub(super) async fn preview(
        &mut self,
        host: &Host,
        folder: &str,
        stop: &Arc<AtomicBool>,
    ) -> Reply<Option<String>> {
        self.adapter = Adapter::Configured;
        let Some(j) = self.job.as_ref() else {
            if self.wait.is_some() {
                return Ok(Some(
                    "A held worker requires provider routing. Check Providers.".into(),
                ));
            }
            return Ok(None);
        };
        let order = providers::order(&host.desk()?.db, j).map_err(failure)?;
        if order
            .iter()
            .any(|v| v == "native" || providers::astra_effort(v).is_some())
        {
            let (profile, project, cancel) =
                (host.profile.clone(), PathBuf::from(folder), stop.clone());
            tauri::async_runtime::spawn_blocking(move || {
                account::refresh_for_cancellable(&profile, &project, &cancel)
            })
            .await
            .map_err(|_| "Account check interrupted.")?
            .map_err(failure)?;
        }
        let at = now();
        let offers = provider_host::offers(&host.profile, &j.project, at);
        let p=providers::settings_with_evidence(&host.desk()?.db,json!({"op":"preview","expected":j.revision,"project":j.project,"job":j.job,
            "team":j.team,"order":j.order,"slot":j.slot,"role":j.role,"private":true,"capabilities":j.capabilities}),&offers,at).map_err(failure)?;
        let Some(lane) = p["lane"].as_str() else {
            if let Some(wait) = quota_wait(&p, &offers, at) {
                self.wait = Some(wait);
            }
            if order.is_empty() {
                self.wait = None;
            }
            return Ok(Some(format!(
                "Worker {} held. {} Check Providers.",
                j.slot.unwrap_or_default(),
                p["reason"].as_str().unwrap_or_default()
            )));
        };
        if let Some(mut prior) = self.wait.clone().filter(|v| v["lane"] == lane) {
            prior["manual"] = json!(true);
            if !providers::recovery::verified(&host.desk()?.db, &prior, Some(j), &offers, at)
                .map_err(failure)?
            {
                return Ok(Some(format!(
                    "Worker {} held. Fresh coverage remains unconfirmed.",
                    j.slot.unwrap_or_default()
                )));
            }
        }
        self.adapter = Adapter::resolve(lane, &self.capability).map_err(failure)?;
        self.wait = None;
        Ok(None)
    }
    pub(super) fn execute(
        &self,
        host: &Host,
        request: &Request,
        exe: Option<&Path>,
        folder: &Path,
        stop: &AtomicBool,
        meter: &mut Meter,
    ) -> Result<String> {
        ensure!(
            self.job.is_some() == self.adapter.lane().is_some(),
            "This destination needs approval."
        );
        let with_db = || host.desk().map_err(anyhow::Error::msg);
        let db = with_db()?;
        let q = providers::job(
            &db.db,
            &id(),
            &self.run,
            &self.task,
            vec![self.capability.clone()],
        )?;
        ensure!(
            self.job.as_ref().map(|v| v.revision) == q.as_ref().map(|v| v.revision),
            "Provider policy changed. Review again."
        );
        let ticket = if let Some(j) = &self.job {
            let evidence = provider_host::offers(&host.profile, &j.project, now());
            match providers::reserve(&db.db, j, &evidence, now())? {
                Decision::Reserved {
                    ticket,
                    lane,
                    ceiling_micros,
                } => {
                    if ceiling_micros != 0 || self.adapter.lane() != Some(lane.as_str()) {
                        providers::settle(
                            &db.db,
                            &ticket,
                            Outcome::Cancelled,
                            &providers::Usage::default(),
                            now(),
                        )?;
                        anyhow::bail!("Provider selection changed. Review again.")
                    }
                    Some(ticket)
                }
                Decision::Paused(reason) => {
                    if let Some(mut wait) =
                        providers::recovery::wait_for(&db.db, &j.id, &evidence, now())?
                    {
                        wait["revision"] = json!(j.revision);
                        return Err(QuotaPause(wait).into());
                    }
                    anyhow::bail!("{reason}")
                }
                Decision::Disabled => anyhow::bail!("Provider routing changed."),
            }
        } else {
            None
        };
        drop(db);
        let output = (|| -> Result<String> {
            ensure!(!stop.load(Ordering::Acquire), "Stopped.");
            if !self.uses_cli() {
                ensure!(
                    self.capability == "text",
                    "Only isolated text proposals support local inference."
                );
                crate::local_model::text(
                    &host.profile,
                    self.run["project"].as_str().context("Missing project.")?,
                    true,
                    &request.prompt,
                    stop,
                )
            } else {
                let level = match &self.adapter {
                    Adapter::Astra { effort, .. } => Some(*effort),
                    Adapter::Configured => None,
                    Adapter::Local => anyhow::bail!("Local inference cannot use the CLI."),
                };
                runner::execute_selected(
                    request,
                    exe.context("Missing CLI approval.")?,
                    &host.profile,
                    stop,
                    folder,
                    level,
                    meter,
                )
                .map_err(anyhow::Error::msg)
            }
        })();
        if let Some(ticket) = ticket {
            let state = if output.is_ok() {
                Outcome::Success
            } else if stop.load(Ordering::Acquire) {
                Outcome::Cancelled
            } else {
                Outcome::Failed
            };
            meter.usage.cost_micros = Some(0);
            providers::settle(&with_db()?.db, &ticket, state, &meter.usage, now())?;
        }
        output
    }
}

#[test]
fn quota_preview_uses_verified_exhaustion_only_and_never_reserves() -> Result<()> {
    let db = Connection::open_in_memory()?;
    let mut policy = providers::settings(&db, json!({"op":"get"}))?["policy"].clone();
    policy["enabled"] = json!(true);
    policy["allowPrivate"] = json!(["native"]);
    policy["order"] = json!(["native"]);
    providers::settings(&db, json!({"op":"save","expected":0,"policy":policy}))?;
    let check = |e: providers::Evidence| -> Result<Option<Value>> {
        let offers = [e];
        let p = providers::settings_with_evidence(
            &db,
            json!({"op":"preview","expected":1,"project":"example",
            "job":"batch","role":"implementer","private":true,"capabilities":["text"]}),
            &offers,
            100,
        )?;
        Ok(quota_wait(&p, &offers, 100))
    };
    let mut e = providers::Evidence::subscription("native", 95, true, vec!["text".into()]);
    assert!(check(e.clone())?.is_none());
    e.status = providers::Availability::Unknown;
    assert!(check(e.clone())?.is_none());
    e.status = providers::Availability::Unavailable;
    assert!(check(e.clone())?.is_none());
    e.status = providers::Availability::Exhausted;
    assert!(check(e.clone())?.unwrap()["resetAt"].is_null());
    e.reset_at = Some(700);
    let wait = check(e.clone())?.unwrap();
    assert_eq!(wait["resetAt"], 700);
    assert_eq!(wait["kind"], "subscription");
    e.valid_until = 100;
    assert!(check(e)?.is_none());
    assert_eq!(
        providers::settings(&db, json!({"op":"get"}))?["recent"],
        json!([])
    );
    Ok(())
}
#[test]
fn portable_routes_reject_unimplemented_providers_instead_of_selecting_another_model() {
    for lane in ["google-neon", "openai-astra", "deepseek-api", "unknown", ""] {
        assert!(Adapter::resolve(lane, "text").is_err());
    }
    assert!(Adapter::resolve("local-gguf", "tools").is_err());
    assert_eq!(
        Adapter::resolve("local-gguf", "text").unwrap(),
        Adapter::Local
    );
    for (id, selector) in providers::astra_lanes().chain(std::iter::once(("native", "medium"))) {
        let adapter = Adapter::resolve(id, "text").unwrap();
        assert_eq!(adapter.lane(), Some(id));
        assert!(matches!(adapter,Adapter::Astra{effort,..} if effort==selector));
    }
    assert!(Adapter::Configured.lane().is_none());
}

#[test]
fn portable_native_preview_describes_the_same_adapter_as_dispatch() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let db = Connection::open_in_memory()?;
    let result = provider_host::settings(profile.path(), &db, json!({"op":"get"}))?;
    let lane = result["lanes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "native")
        .unwrap();
    assert_eq!(lane["effort"], provider_host::PORTABLE_NATIVE_EFFORT);
    assert_eq!(lane["model"], "GPT-6.3 Astra");
    assert_eq!(lane["billing"], "subscription");
    Ok(())
}
