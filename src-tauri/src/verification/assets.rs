//! Standalone media is checked from actual deliverables copied into a
//! generated inspection project. The user's own code tests remain separate.
use super::*;
use crate::{Harness, artifacts, projects};
use serde::{Deserialize, Serialize};
use std::path::Path;
mod audio;
mod blender;
#[cfg(test)]
pub(crate) fn sample_scene(root: &Path) -> Result<Vec<u8>> {
    blender::fixture(root)
}
mod motion;
#[cfg(test)]
mod tests;
mod visual;

#[derive(Serialize, Deserialize, PartialEq, Debug, Clone)]
pub(crate) struct Observation {
    pub observed: String,
    pub artifacts: Vec<String>,
    pub images: Vec<String>,
    pub capture: Option<String>,
    pub fingerprint: String,
}
impl Observation {
    pub(crate) fn binding(&self, c: &Candidate, run: &Value, kind: &str) -> Result<String> {
        Ok(hash(serde_json::to_vec(&(
            fingerprint(c)?,
            &run["id"],
            &run["revision"],
            kind,
            self,
        ))?))
    }
}

pub(super) fn mixed_blender(c:&Candidate)->bool{
    c.touched.iter().any(|p|blender::scene(p)) && !blender_only(c)
}
fn blender_only(c: &Candidate) -> bool {
    c.touched.iter().any(|name| blender::scene(name))
        && c.touched.iter().all(|n| {
            blender::scene(n)
                || !matches!(
                    asset(n),
                    Some(Asset::Image | Asset::Model | Asset::Material)
                )
        })
}
pub(crate) fn media_only(c: &Candidate) -> bool {
    c.touched.iter().any(|p| asset(p).is_some())
        && c.touched.iter().all(|p| {
            asset(p).is_some()
                || super::runtime::documentation(p)
                || super::runtime::companion(&c.path, &c.touched).as_ref() == Some(p)
        })
}

// A moving export supplies its own visual evidence. When there are
// separate stills, models or materials, each still needs the visual viewer.
pub(crate) fn motion_visual(c: &Candidate) -> bool {
    c.touched.iter().any(|p| asset(p) == Some(Asset::Motion))
        && !c.touched.iter().any(|p| {
            matches!(
                asset(p),
                Some(Asset::Image | Asset::Model | Asset::Material)
            )
        })
}

impl Harness {
    pub(crate) fn prove_asset(
        &self,
        task: &Value,
        c: &Candidate,
        kind: &str,
        guard: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<Observation> {
        guard()?;
        let project = s(task, "project");
        let run = s(task, "run");
        let result = match kind {
            "blend-geometry" => blender::run(self,project,c,guard),
            "visual" if blender_only(c) => blender::run(self, project, c, guard),
            "visual" => visual::run(self, project, c, run, guard),
            "audio" => audio::run(self, project, c, task, guard),
            "motion" | "audiovisual" => motion::run(self, project, c, task, guard, kind == "audiovisual"),
            "performance" | "hitbox" | "multiplayer" => bail!(
                "Standalone previews cannot establish {kind}. Supply an active scene and the corresponding runtime assertions."
            ),
            _ => bail!("No standalone check for {kind}."),
        }?;
        guard()?;
        Ok(result)
    }

    pub(crate) fn validate_asset(&self, run: &Value, c: &Candidate, row: &Value) -> Result<()> {
        let project = s(run, "project");
        let kind = s(row, "kind");
        let proof: Observation = serde_json::from_value(row["assetProof"].clone())?;
        ensure!(
            row["project"] == project
                && row["run"] == run["id"]
                && row["tree"] == c.tree
                && row["revision"] == run["revision"]
                && row["status"] == "passed"
                && yes(row, "accessible")
                && !proof.artifacts.is_empty()
                && !proof.images.is_empty()
                && row["observed"] == proof.observed
                && row["artifacts"] == json!(proof.artifacts)
                && row["captureFingerprint"] == proof.binding(c, run, kind)?,
            "Missing, changed or stale standalone evidence."
        );
        for key in &proof.artifacts {
            self.object(project, key)?;
        }
        ensure!(
            proof.images.iter().all(|key| proof.artifacts.contains(key)),
            "Invalid preview evidence."
        );
        match kind {
            "audiovisual" => motion::verify(self, project, c, &proof, true),
            "motion" => motion::verify(self, project, c, &proof, false),
            "visual" if motion_visual(c) => motion::verify(self, project, c, &proof, false),
            "blend-geometry" => blender::verify(self,project,c,&proof),
            "visual" if blender_only(c) => blender::verify(self, project, c, &proof),
            "visual" => visual::verify(self, project, c, row, &proof),
            "audio" => audio::verify(self, project, c, &proof),
            _ => bail!("Invalid standalone evidence category."),
        }
    }
}
