//! Share successful host version checks, never worker access, handles, raw
//! process output or failure details. The caller still selects and authorizes
//! the tool on every request.
use super::{Command, Probe};
use crate::codex::inventory::{Stamp, identify};
use anyhow::{Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    ffi::OsStr,
    path::Path,
    sync::{Arc, Mutex, OnceLock},
};

const LIMIT: usize = 32;
type Slot = Arc<OnceLock<Option<Probe>>>;
type Key = (Stamp, [u8; 32]);

// The child has an explicit, filtered environment, including a thread-local
// tool PATH. Compare it without retaining environment values.
fn scope(name: &str, cmd: &Command) -> [u8; 32] {
    let mut hash = Sha256::new();
    let mut field = |s: &OsStr| {
        let bytes = s.as_encoded_bytes();
        hash.update(bytes.len().to_le_bytes());
        hash.update(bytes);
    };
    field(OsStr::new(name));
    field(cmd.get_current_dir().unwrap_or(Path::new("")).as_os_str());
    for arg in cmd.get_args() {
        field(arg);
    }
    for (key, value) in cmd.get_envs() {
        field(key);
        field(value.unwrap_or_default());
    }
    hash.finalize().into()
}

pub(super) struct Cache(Mutex<VecDeque<(Key, Slot)>>);

impl Cache {
    pub(super) const fn new() -> Self {
        Self(Mutex::new(VecDeque::new()))
    }

    fn slot(&self, key: Key, refresh: bool) -> Slot {
        let Ok(mut entries) = self.0.lock() else {
            return Slot::default();
        };
        // Only the index is locked. A slow CLI must not hold up unrelated tools.
        if let Some(i) = entries.iter().position(|(k, _)| k == &key) {
            let (_, old) = entries.remove(i).unwrap();
            if !refresh && !matches!(old.get(), Some(None)) {
                entries.push_back((key, old.clone()));
                return old;
            }
        }
        if entries.len() >= LIMIT {
            let Some(i) = entries.iter().position(|(_, slot)| slot.get().is_some()) else {
                // All slots are busy. Prefer an independent check to an unbounded cache.
                return Slot::default();
            };
            entries.remove(i);
        }
        let slot = Slot::default();
        entries.push_back((key, slot.clone()));
        slot
    }

    pub(super) fn resolve(
        &self,
        name: &str,
        exe: &Path,
        refresh: bool,
        cmd: Command,
        probe: impl FnOnce(Command) -> Result<Probe>,
    ) -> Result<Probe> {
        // Some supported launchers cannot supply a stable file identity.
        // Preserve their normal probe behavior without sharing any results.
        let Some((_held, stamp)) = identify(exe) else {
            return probe(cmd);
        };
        let slot = self.slot((stamp.clone(), scope(name, &cmd)), refresh);
        let verify = || -> Result<()> {
            ensure!(
                identify(exe).is_some_and(|(_, after)| after == stamp),
                "The selected {name} executable changed during preflight. Check Settings and retry."
            );
            Ok(())
        };
        let mut local = None;
        let result = slot.get_or_init(|| {
            let measured = probe(cmd).and_then(|facts| {
                verify()?;
                Ok(facts)
            });
            let shared = measured
                .as_ref()
                .ok()
                .filter(|p| p.version.len() <= 64)
                .cloned();
            local = Some(measured);
            shared
        });
        if let Some(measured) = local {
            return measured;
        }
        verify()?;
        result.clone().ok_or_else(|| {
            anyhow::anyhow!("A concurrent {name} preflight failed. Check Settings and retry.")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        sync::{
            Barrier,
            atomic::{AtomicUsize, Ordering},
        },
    };

    // Commands are descriptors only. Every detector below is synthetic.
    fn command(exe: &Path, scope: &str) -> Command {
        let mut cmd = Command::new(exe);
        cmd.env_clear()
            .current_dir(exe.parent().unwrap())
            .env("PATH", scope);
        cmd
    }
    fn detected(sequence: usize) -> Probe {
        Probe {
            version: format!("1.0.{sequence}"),
            image: Some(sequence % 2 == 1),
        }
    }

    #[test]
    fn eight_cold_workers_share_one_probe_without_serializing_other_tools() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let exe = temp.path().join("tool.exe");
        fs::write(&exe, b"fixture")?;
        let cache = Cache::new();
        let calls = AtomicUsize::new(0);
        let ready = Barrier::new(8);
        let launch = || -> Result<Probe> {
            ready.wait();
            cache.resolve("codex", &exe, false, command(&exe, "one"), |_| {
                let n = calls.fetch_add(1, Ordering::SeqCst) + 1;
                Ok(detected(n))
            })
        };
        std::thread::scope(|scope| -> Result<()> {
            let workers = (0..8).map(|_| scope.spawn(&launch)).collect::<Vec<_>>();
            for worker in workers {
                let result = worker.join().unwrap()?;
                assert_eq!(result.version, "1.0.1");
                assert_eq!(result.image, Some(true));
            }
            Ok(())
        })?;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        cache.resolve("git", &exe, false, command(&exe, "one"), |_| {
            assert!(cache.0.try_lock().is_ok(), "Index held while detecting");
            Ok(detected(1))
        })?;
        eprintln!("8 simultaneous synthetic requests, 1 compatible version and flag probe");
        Ok(())
    }

    #[test]
    fn refreshed_or_replaced_tools_and_distinct_environments_do_not_inherit_results() -> Result<()>
    {
        let temp = tempfile::tempdir()?;
        let exe = temp.path().join("tool.exe");
        fs::write(&exe, b"old")?;
        let cache = Cache::new();
        let calls = std::cell::Cell::new(0);
        let run = |name: &str, env: &str, refresh: bool| {
            cache.resolve(name, &exe, refresh, command(&exe, env), |_| {
                calls.set(calls.get() + 1);
                Ok(detected(calls.get()))
            })
        };
        assert_eq!(run("codex", "one", false)?.version, "1.0.1");
        assert_eq!(run("codex", "two", false)?.version, "1.0.2");
        assert_eq!(run("git", "one", false)?.version, "1.0.3");
        assert_eq!(run("codex", "one", false)?.version, "1.0.1");
        assert_eq!(run("codex", "one", true)?.version, "1.0.4");
        assert_eq!(run("codex", "one", false)?.image, Some(false));

        let modified = exe.metadata()?.modified()?;
        let replacement = temp.path().join("update.exe");
        fs::write(&replacement, b"new")?;
        fs::File::options()
            .write(true)
            .open(&replacement)?
            .set_modified(modified)?;
        fs::rename(&replacement, &exe)?;
        assert_eq!(exe.metadata()?.modified()?, modified);
        assert_eq!(run("codex", "one", false)?.version, "1.0.5");
        assert_eq!(run("codex", "two", false)?.version, "1.0.6");

        let failure = cache.resolve("codex", &exe, true, command(&exe, "one"), |_| {
            anyhow::bail!("Private error")
        });
        assert!(failure.is_err());
        assert_eq!(run("codex", "one", false)?.version, "1.0.7");
        fs::hard_link(&exe, temp.path().join("alias.exe"))?;
        assert_eq!(run("codex", "one", false)?.version, "1.0.8");
        assert_eq!(run("codex", "one", false)?.version, "1.0.9");
        Ok(())
    }

    #[test]
    fn retention_is_bounded_and_oversized_reports_are_never_shared() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let exe = temp.path().join("tool.exe");
        fs::write(&exe, b"fixture")?;
        let cache = Cache::new();
        for i in 0..LIMIT + 4 {
            cache.resolve("codex", &exe, false, command(&exe, &i.to_string()), |_| {
                Ok(detected(i))
            })?;
        }
        assert_eq!(cache.0.lock().unwrap().len(), LIMIT);
        let rechecked = cache.resolve("codex", &exe, false, command(&exe, "0"), |_| {
            Ok(detected(900))
        })?;
        assert_eq!(rechecked.version, "1.0.900");
        for _ in 0..2 {
            cache.resolve("codex", &exe, false, command(&exe, "large"), |_| {
                Ok(Probe {
                    version: "1".repeat(3000),
                    image: None,
                })
            })?;
        }
        let checked = cache.resolve("codex", &exe, false, command(&exe, "large"), |_| {
            Ok(detected(901))
        })?;
        assert_eq!(checked.version, "1.0.901");
        assert_eq!(cache.0.lock().unwrap().len(), LIMIT);
        Ok(())
    }
}
