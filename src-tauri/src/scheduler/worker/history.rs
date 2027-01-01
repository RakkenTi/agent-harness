mod references;
use super::*;

struct Conversation {
    _temp: tempfile::TempDir,
    h: Harness,
    project: Value,
}

impl Conversation {
    fn new() -> Result<Self> {
        let root = tempfile::tempdir()?;
        let h = Harness::open(&root.path().join("workspace"))?;
        let project = h.snapshot()?["projects"][0]["id"].clone();
        Ok(Self {
            _temp: root,
            h,
            project,
        })
    }
    fn reopen(self) -> Result<Self> {
        let Self { _temp, h, project } = self;
        let path = h.profile().to_owned();
        drop(h);
        Ok(Self {
            h: Harness::open(&path)?,
            _temp,
            project,
        })
    }
    fn say(&self, at: usize, mode: &str, text: &str) -> Result<()> {
        let workers = if mode == "swarm" { 2 } else { 1 };
        let options = json!({"access":"read","route":"queue","count":workers,"mode":if workers>1{"swarm"}else{"solo"},"astra":if workers>1{"standard"}else{mode},"effort":"medium"});
        self.h.apply(serde_json::from_value(json!({"id":id(),"project":self.project,"chat":"history","branch":"main","expected":at,"action":{"kind":"send","options":options,"text":text}}))?)?;
        Ok(())
    }
    fn next(&self, expected: &str) -> Result<Job> {
        let j = self
            .h
            .write(|tx| queue::claim(tx, 0))?
            .context("missing queued turn")?;
        assert_eq!(role(&j.task), expected);
        Ok(j)
    }
    fn finish(&self, j: &Job, reply: &str) -> Result<()> {
        self.h.finish(j,Ok(json!({"text":reply,"thread":id(),"context":1000,"window":128000,"resumeVersion":hash("synthetic-receipt")})))
    }
}

#[test]
fn change_back_rebuilds_with_the_intervening_request_and_reply_after_restart() -> Result<()> {
    for (original, other) in [("standard", "persistent"), ("persistent", "standard")] {
        let c = Conversation::new()?;
        c.say(0, original, "Remember the earlier request.")?;
        let one = c.next("assistant")?;
        assert!(c.h.turn(&one, None, false)?.resume.is_none());
        c.finish(&one, "First note")?;
        c.say(1, other, "New requirement: Tideglass")?;
        let two = c.next("assistant")?;
        assert!(c.h.turn(&two, None, false)?.resume.is_none());
        c.finish(&two, "The agreed name is Emerald")?;
        let c = c.reopen()?;
        c.say(2, original, "Which requirement and name?")?;
        let three = c.next("assistant")?;
        let turn = c.h.turn(&three, None, false)?;
        assert!(
            turn.resume.is_none(),
            "Attempt to resume before the intervening turn"
        );
        assert!(turn.text.contains("Tideglass") && turn.text.contains("Emerald"));
        c.finish(&three, "Both confirmed")?;
        c.say(3, original, "One more question")?;
        let normal = c.next("assistant")?;
        let turn = c.h.turn(&normal, None, false)?;
        assert!(
            turn.resume.is_some(),
            "same mode should continue the latest valid thread"
        );
        assert!(!turn.text.contains("Tideglass"));
    }
    Ok(())
}

#[test]
fn an_intervening_swarm_replays_its_final_answer_but_no_private_notes_or_future_input() -> Result<()>
{
    let c = Conversation::new()?;
    c.say(0, "standard", "Previous task")?;
    let first = c.next("assistant")?;
    c.h.turn(&first, None, false)?;
    c.finish(&first, "Before the team")?;
    c.say(1, "swarm", "Choose one colour for the boat")?;
    for _ in 0..2 {
        let worker = c.next("researcher")?;
        c.h.turn(&worker, None, false)?;
        c.finish(&worker, "Internal suggestion: apricot")?;
    }
    let lead = c.next("lead")?;
    c.h.turn(&lead, None, false)?;
    c.finish(&lead, "Final colour: vermilion")?;
    c.say(2, "standard", "What was the decision?")?;
    c.say(3, "standard", "Future cobalt")?;
    let c = c.reopen()?;
    let after = c.next("assistant")?;
    let turn = c.h.turn(&after, None, false)?;
    assert!(turn.resume.is_none());
    assert!(turn.text.contains("boat") && turn.text.contains("vermilion"));
    assert!(!turn.text.contains("apricot") && !turn.text.contains("cobalt"));
    c.finish(&after, "Decision recalled")?;
    let last = c.next("assistant")?;
    assert!(c.h.turn(&last, None, false)?.resume.is_some());
    Ok(())
}

#[test]
fn edits_to_the_ordered_history_during_dispatch_invalidate_continuation() -> Result<()> {
    let c = Conversation::new()?;
    c.say(0, "standard", "Old instruction")?;
    let first = c.next("assistant")?;
    c.h.turn(&first, None, false)?;
    c.h.write(|tx| {
        let mut msg = tx.get("messages", s(&first.run, "message"))?;
        msg["text"] = json!("Corrected request");
        tx.put("messages", &msg)
    })?;
    c.finish(&first, "I saw the old version.")?;
    c.say(1, "standard", "Check the original.")?;
    let second = c.next("assistant")?;
    let turn = c.h.turn(&second, None, false)?;
    assert!(turn.resume.is_none() && turn.text.contains("Corrected request"));
    Ok(())
}

#[test]
#[ignore = "Four short read-only Astra turns in a disposable empty project"]
fn alternating_modes_recall_live() -> Result<()> {
    let mut c = Conversation::new()?;
    let a = format!("A{}", &id()[..7]);
    let b = format!("B{}", &id()[..7]);
    let requests = [
        (
            "standard",
            "No tools. Reply only READY.".to_owned(),
            "READY",
        ),
        (
            "persistent",
            format!(
                "No tools. Remember the pearl label {a} for this conversation. Reply only SAVED."
            ),
            "SAVED",
        ),
        (
            "standard",
            format!(
                "No tools. Also remember the pine label {b}. Reply only with the previously saved pearl label."
            ),
            a.as_str(),
        ),
        (
            "persistent",
            "No tools. Reply only with the pine label supplied in my previous turn.".to_owned(),
            b.as_str(),
        ),
    ];
    let mut seen = std::collections::HashSet::new();
    for (i, (mode, request, reply)) in requests.into_iter().enumerate() {
        if i == 2 {
            c = c.reopen()?;
        }
        c.say(i, mode, &request)?;
        let job = c.next("assistant")?;
        let result = c.h.perform(&job)?;
        assert_eq!(s(&result, "text").trim(), reply);
        c.h.finish(&job, Ok(result))?;
        let row = c.h.write(|tx| tx.get("attempts", s(&job.attempt, "id")))?;
        assert!(seen.insert(s(&row, "thread").to_owned()));
        assert_eq!(
            row["runtimeSelector"],
            if mode == "persistent" {
                "persistent"
            } else {
                "medium"
            }
        );
        assert!(row["reconstructed"] == true && row["historyThrough"].is_string());
        println!(
            "turn {} mode={} pid={} thread={} selector={} reply={} history={}",
            i + 1,
            mode,
            row["pid"],
            row["thread"],
            row["runtimeSelector"],
            reply,
            row["historyThrough"]
        );
    }
    Ok(())
}

#[test]
fn main_compaction_matches_history_and_survives_reopen() -> Result<()> {
    for mode in ["standard", "persistent"] {
        let c = Conversation::new()?;
        c.say(0, mode, "One complete message")?;
        let j = c.next("assistant")?;
        assert!(!c.h.turn(&j, None, false)?.writable);
        c.finish(&j, "First reply")?;
        c.h.write(|tx| {
            let mut a = tx.get("attempts", s(&j.attempt, "id"))?;
            a["runtimeModel"] = json!(codex::MODEL);
            a["runtimeSandbox"] = json!("read-only");
            tx.put("attempts", &a)
        })?;
        let c = c.reopen()?;
        c.say(1, "standard", "/compact")?;
        let compact = c.next("compact")?;
        assert_eq!(compact.task["compactFrom"], j.attempt["id"]);
        assert_eq!(compact.attempt["scope"], j.attempt["scope"]);
        assert_eq!(compact.attempt["resolvedMode"], mode);
        let turn = c.h.turn(&compact, None, false)?;
        assert!(!turn.writable);
        assert!(turn.resume.is_some());
    }
    Ok(())
}

#[test]
fn a_swarm_cannot_compact_a_previous_answer_or_a_research_thread() -> Result<()> {
    for prior in [false, true] {
        let c = Conversation::new()?;
        if prior {
            c.say(0, "standard", "Initial request")?;
            let j = c.next("assistant")?;
            c.h.turn(&j, None, false)?;
            c.finish(&j, "Initial reply")?;
            c.h.write(|tx| {
                let mut a = tx.get("attempts", s(&j.attempt, "id"))?;
                a["runtimeModel"] = json!(codex::MODEL);
                a["runtimeSandbox"] = json!("read-only");
                tx.put("attempts", &a)
            })?;
        }
        let rev = usize::from(prior);
        c.say(rev, "swarm", "Compare the two approaches")?;
        for role in ["researcher", "researcher", "lead"] {
            let j = c.next(role)?;
            assert!(!c.h.turn(&j, None, false)?.writable);
            c.finish(&j, "Compared approaches")?;
        }
        let before = c.h.snapshot()?;
        assert!(c.say(rev + 1, "standard", "/compact").is_err());
        let after = c.h.snapshot()?;
        for kind in ["attempts", "tasks", "runs", "messages"] {
            assert_eq!(after[kind], before[kind]);
        }
    }
    Ok(())
}

#[test]
fn resumed_draft_uses_a_read_only_turn_for_each_worker() -> Result<()> {
    let c = Conversation::new()?;
    let options = json!({"mode":"swarm","access":"read","count":2,"workerModes":{"1":"persistent","2":"standard"}});
    let send = |action: Value| {
        serde_json::from_value(
            json!({"id":id(),"project":c.project,"chat":"history","branch":"main","expected":0,"action":action}),
        )
    };
    c.h.apply(send(json!({"kind":"draft","text":"Compare two approaches","stamp":1,"selection":[0,0],"attachments":[],"options":options}))?)?;
    let c = c.reopen()?;
    let draft = c.h.snapshot()?["drafts"][0].clone();
    c.h.apply(serde_json::from_value(
        json!({"id":id(),"project":c.project,"chat":"history","branch":"main","expected":0,
        "action":{"kind":"send","text":draft["text"],"options":draft["options"]}}),
    )?)?;
    for expected in ["persistent", "standard"] {
        let j = c.next("researcher")?;
        assert_eq!(j.attempt["resolvedMode"], expected);
        let turn = c.h.turn(&j, None, false)?;
        assert!(!turn.writable);
        c.finish(&j, "Research note")?;
    }
    Ok(())
}

#[test]
fn reply_followup_recovers_long_answer_before_acknowledgment() -> Result<()> {
    let c = Conversation::new()?;
    c.say(0, "standard", "List the issues")?;
    let first = c.next("assistant")?;
    c.h.turn(&first, None, false)?;
    let original = format!("{}#1 Final issue", "Issue • details ".repeat(700));
    c.finish(&first, &original)?;
    c.say(
        1,
        "standard",
        "Format your response in a more readable way.",
    )?;
    let second = c.next("assistant")?;
    c.h.turn(&second, None, false)?;
    c.finish(&second, "I'll format future responses.")?;
    c.say(
        2,
        "standard",
        "No not future responses, I just meant the previous response.",
    )?;
    let third = c.next("assistant")?;
    let turn = c.h.turn(&third, None, true)?;
    assert_eq!(turn.text.matches(&original).count(), 1);
    assert!(turn.text.contains("I'll format future responses."));
    Ok(())
}

#[test]
fn fresh_dispatch_replays_only_full_pinned_replies_once() -> Result<()> {
    let c = Conversation::new()?;
    c.say(0, "standard", "Keep the previous design")?;
    let first = c.next("assistant")?;
    c.h.turn(&first, None, false)?;
    c.finish(&first, "Pinned review: keep all ramp markings.")?;
    c.h.write(|tx| {
        let mut m = tx
            .scoped("messages", c.project.as_str().unwrap(), Some("history"))?
            .into_iter()
            .find(|m| m["role"] == "assistant")
            .context("Missing reply")?;
        m["pinned"] = json!(true);
        tx.put("messages", &m)
    })?;
    c.say(1, "standard", "Which markings?")?;
    let next = c.next("assistant")?;
    let turn = c.h.turn(&next, None, true)?;
    assert_eq!(
        turn.text
            .matches("Pinned review: keep all ramp markings.")
            .count(),
        1
    );
    assert!(turn.text.contains("Which markings?"));
    let packet = json!({"requirements":[{"role":"assistant","id":"too-long","pinned":true,"text":"x".repeat(10200)}]});
    let mut rendered = Default::default();
    assert!(context::render(&packet, &mut rendered).contains("full item retained"));
    assert!(rendered.is_empty());
    Ok(())
}
