//! Validate a single proposed edit graph. Separate runs, retries and review
//! tasks are never deduplicated by comparing snippets of their prompts.
use super::*;

impl Assignment {
    pub(super) fn criteria(&self) -> &[String] {
        if self.checks.is_empty() {
            std::slice::from_ref(&self.objective)
        } else {
            &self.checks
        }
    }

    fn same_work(&self, other: &Self) -> bool {
        // Keep case, whitespace, negations, quality settings and check order.
        // Only ownership and the declared media are unordered sets.
        let files = |a: &Self| a.paths.iter().map(|p| key(p)).collect::<HashSet<_>>();
        let media = |a: &Self| {
            a.outputs
                .iter()
                .map(std::mem::discriminant)
                .collect::<HashSet<_>>()
        };
        self.objective == other.objective
            && self.specialty == other.specialty
            && self.criteria() == other.criteria()
            && files(self) == files(other)
            && media(self) == media(other)
    }
}

// Return one edge per explicitly named input in first-mentioned order. Keep
// direct edges even when the same input is reachable through another worker.
pub(super) fn validate(work: &[Assignment]) -> Result<Vec<Vec<usize>>> {
    ensure!((1..=32).contains(&work.len()), "Select 1 to 32 assignments");
    let mut inputs = Vec::with_capacity(work.len());
    let mut owned = Vec::new();
    for (i, item) in work.iter().enumerate() {
        ensure!(
            (1..=64).contains(&item.paths.len()) && !item.objective.trim().is_empty(),
            "Each worker needs an objective and explicit file ownership."
        );
        let mut deps = Vec::new();
        for &n in &item.after {
            ensure!(
                n > 0 && n <= i,
                "A dependency must reference an earlier assignment."
            );
            if !deps.contains(&n) {
                deps.push(n);
            }
        }
        inputs.push(deps);
        for path in &item.paths {
            validate_relative(path)?;
            // A trailing separator sorts parents immediately before children
            // even if a sibling name such as "icons-old" shares the prefix.
            owned.push((format!("{}/", key(path)), i, path.as_str()));
        }
    }
    owned.sort_unstable();
    for pair in owned.windows(2) {
        let (_, a, first) = &pair[0];
        let (_, b, second) = &pair[1];
        if !overlap(first, second) {
            continue;
        }
        if a != b
            && inputs[*a].len() == inputs[*b].len()
            && inputs[*a].iter().all(|n| inputs[*b].contains(n))
            && work[*a].same_work(&work[*b])
        {
            bail!(
                "Duplicate assignment. Workers {} and {} have the same work, inputs and files. Keep one owner and update any references to it.",
                a + 1,
                b + 1
            );
        }
        bail!("Conflicting ownership for {second}. Assign it to one worker.");
    }
    Ok(inputs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proposed() -> Value {
        json!({"tasks":[
            {"objective":"Prepare the input","paths":["a.txt"]},
            {"objective":"Prepare the input","paths":["b.txt"]},
            {"objective":"Render 16 frames","paths":["art/scene.py","preview.mp4"],"outputs":["motion","audio"],"after":[1,2]},
            {"objective":"Render 16 frames","paths":["PREVIEW.MP4",r"ART\scene.py"],"checks":["Render 16 frames"],"outputs":["audio","motion"],"after":[2,1,2]}
        ]})
    }

    #[test]
    fn duplicate_detected_before_writes_in_manual_preview_and_scoped_plan() -> Result<()> {
        let proposal: Proposal = serde_json::from_value(proposed())?;
        let options: Options =
            serde_json::from_value(json!({"access":"write","assignments":proposal.tasks}))?;
        let scope = json!({"scopedPlan":true,"count":4,"options":{"paths":["a.txt","b.txt","art/scene.py","preview.mp4"]}});
        for error in [
            routing::preview("Build the preview", &options, 4).unwrap_err(),
            validate_scoped_plan(&scope, &proposal.tasks).unwrap_err(),
            validate(&proposal.tasks).unwrap_err(),
        ] {
            assert!(error.to_string().contains("Workers 3 and 4"), "{error}");
        }
        Ok(())
    }

    #[test]
    fn changed_intent_or_inputs_are_conflicts_only_when_files_overlap() -> Result<()> {
        for (field, value) in [
            ("objective", json!("Do not render 16 frames")),
            ("objective", json!("Render 32 frames")),
            ("specialty", json!("Independent audio mix")),
            ("checks", json!(["Stereo 48 kHz"])),
            ("after", json!([2])),
            ("outputs", json!(["motion"])),
            ("paths", json!(["preview.mp4", "other.py"])),
        ] {
            let mut source = proposed();
            source["tasks"][3][field] = value;
            let mut proposal: Proposal = serde_json::from_value(source)?;
            let error = validate(&proposal.tasks).unwrap_err();
            assert!(
                error.to_string().contains("Conflicting ownership"),
                "{field}: {error}"
            );
            proposal.tasks[3].paths = vec!["other.mp4".into()];
            assert!(validate(&proposal.tasks).is_ok());
        }
        let mut proposal: Proposal = serde_json::from_value(proposed())?;
        proposal.tasks[3].paths = vec!["ART".into(), "art-old".into()];
        assert!(validate(&proposal.tasks).is_err());
        proposal.tasks[3].paths = vec!["art-old".into(), "art/other.py".into()];
        assert!(validate(&proposal.tasks).is_ok());
        for invalid in [0, 4, 5] {
            proposal.tasks[3].after = vec![1, 1, invalid];
            assert!(validate(&proposal.tasks).is_err());
        }
        Ok(())
    }

    #[test]
    fn replay_does_not_duplicate_work_and_explicit_inputs_survive() -> Result<()> {
        let mut db = rusqlite::Connection::open_in_memory()?;
        db.execute_batch(include_str!("../schema.sql"))?;
        let tx = Tx(db.transaction()?, std::path::Path::new("."));
        let mut proposal: Proposal = serde_json::from_value(proposed())?;
        let run = json!({"id":"run","project":"p","chat":"chat","branch":"main","revision":1,"objective":"Build","options":{"astra":"standard"}});
        let parent = task(&run, "planner", 0, vec![]);
        tx.put("tasks", &parent)?;
        assert!(build(&tx, &run, &proposal.tasks, Some(&parent)).is_err());
        assert_eq!(for_run(&tx, &run)?, vec![parent.clone()]);
        proposal.tasks[3].paths = vec!["alternate.mp4".into()];
        proposal.tasks[3].after = vec![3, 2, 3, 1, 2];
        build(&tx, &run, &proposal.tasks, Some(&parent))?;
        let rows = for_run(&tx, &run)?;
        assert_eq!(rows.len(), 8);
        assert_eq!(rows[1]["dependencies"], json!([parent["id"]]));
        assert_eq!(rows[2]["dependencies"], json!([parent["id"]]));
        assert_eq!(
            rows[4]["dependencies"],
            json!([parent["id"], rows[3]["id"], rows[2]["id"], rows[1]["id"]])
        );
        assert_eq!(rows[5]["role"], "verification");
        assert_eq!(rows[6]["role"], "critic");
        assert_eq!(rows[7]["role"], "coordinator");
        assert_eq!(rows[6]["dependencies"], json!([rows[5]["id"]]));
        assert_eq!(rows[7]["dependencies"], json!([rows[6]["id"]]));
        assert!(build(&tx, &run, &proposal.tasks, Some(&parent)).is_err());
        assert_eq!(for_run(&tx, &run)?, rows);
        let mut next = run.clone();
        next["id"] = json!("fresh");
        build(&tx, &next, &proposal.tasks, None)?;
        assert_eq!(for_run(&tx, &next)?.len(), 7);
        Ok(())
    }
}
