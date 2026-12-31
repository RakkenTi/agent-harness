//! SCM orchestration independent of Win32. The protected disable marker stays
//! in place during configuration and is restored first on every failed start.
use super::AdminTask;
use anyhow::{Context, Result, bail, ensure};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Start {
    Disabled,
    Manual,
    Automatic,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Registration {
    pub mode: Start,
    pub running: bool,
}

pub(super) trait Control {
    fn inspect(&mut self) -> Result<Option<Registration>>;
    fn block(&mut self, blocked: bool) -> Result<()>;
    fn register_disabled(&mut self) -> Result<()>;
    fn change_start(&mut self, mode: Start) -> Result<()>;
    fn start_and_verify(&mut self) -> Result<()>;
    fn stop_and_wait(&mut self) -> Result<()>;
    fn uninstall(&mut self) -> Result<()>;
}

pub(super) fn apply(control: &mut impl Control, task: AdminTask) -> Result<()> {
    use AdminTask::*;
    ensure!(
        matches!(task, Install | Repair | Disable | Uninstall),
        "Unsupported service action."
    );
    let previous = control.inspect()?;
    match task {
        Disable | Uninstall => {
            control.block(true)?;
            if previous.is_some() {
                control.change_start(Start::Disabled)?;
                control.stop_and_wait()?;
                if task == Uninstall {
                    control.uninstall()?;
                }
            }
            return Ok(());
        }
        Install => ensure!(
            previous.is_none(),
            "Helper is already installed. Disable it and choose Repair."
        ),
        Repair => ensure!(
            !previous
                .context("Install the helper before repairing it.")?
                .running,
            "Disable the helper before repairing it."
        ),
        _ => unreachable!(),
    }
    control.block(true)?;
    if previous.is_none() {
        control.register_disabled()?;
    }
    let launch = (|| -> Result<()> {
        control.change_start(Start::Manual)?;
        control.block(false)?;
        control.start_and_verify()?;
        control.change_start(Start::Automatic)?;
        ensure!(
            control.inspect()?
                == Some(Registration {
                    mode: Start::Automatic,
                    running: true
                }),
            "The verified service did not remain running."
        );
        Ok(())
    })();
    if let Err(cause) = launch {
        let recovery = (|| -> Result<()> {
            control.block(true)?;
            control.change_start(Start::Disabled)?;
            control.stop_and_wait()?;
            if let Some(prior) = previous {
                control.change_start(prior.mode)?;
            } else {
                control.uninstall()?;
            }
            Ok(())
        })();
        if let Err(rollback) = recovery {
            bail!(
                "Service startup failed ({cause}). Rollback needs administrator review ({rollback})."
            );
        }
        bail!("Service startup failed ({cause}). Registration rolled back and access revoked.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use AdminTask::*;
    #[derive(Default)]
    struct Fake {
        service: Option<Registration>,
        blocked: bool,
        fail_start: bool,
        fail_stop: bool,
        stop_early: bool,
        fail_install: bool,
    }
    impl Control for Fake {
        fn inspect(&mut self) -> Result<Option<Registration>> {
            Ok(self.service)
        }
        fn block(&mut self, blocked: bool) -> Result<()> {
            self.blocked = blocked;
            Ok(())
        }
        fn register_disabled(&mut self) -> Result<()> {
            assert!(self.blocked && self.service.is_none());
            ensure!(!self.fail_install, "Install denied.");
            self.service = Some(Registration {
                mode: Start::Disabled,
                running: false,
            });
            Ok(())
        }
        fn change_start(&mut self, mode: Start) -> Result<()> {
            self.service.as_mut().unwrap().mode = mode;
            Ok(())
        }
        fn start_and_verify(&mut self) -> Result<()> {
            assert!(!self.blocked);
            assert_eq!(self.service.unwrap().mode, Start::Manual);
            self.service.as_mut().unwrap().running = !self.stop_early;
            ensure!(!self.fail_start, "Startup timeout");
            Ok(())
        }
        fn stop_and_wait(&mut self) -> Result<()> {
            assert!(self.blocked);
            ensure!(!self.fail_stop, "Still stopping.");
            self.service.as_mut().unwrap().running = false;
            Ok(())
        }
        fn uninstall(&mut self) -> Result<()> {
            assert!(self.blocked && !self.service.take().unwrap().running);
            Ok(())
        }
    }
    #[test]
    fn install_disable_repair_and_uninstall_have_explicit_boundaries() -> Result<()> {
        let mut c = Fake::default();
        assert!(apply(&mut c, Repair).is_err());
        assert!(apply(&mut c, Runtime).is_err());
        apply(&mut c, Install)?;
        assert_eq!(
            c.service,
            Some(Registration {
                mode: Start::Automatic,
                running: true
            })
        );
        assert!(apply(&mut c, Install).is_err() && apply(&mut c, Repair).is_err());
        apply(&mut c, Disable)?;
        assert!(c.blocked);
        assert_eq!(
            c.service,
            Some(Registration {
                mode: Start::Disabled,
                running: false
            })
        );
        apply(&mut c, Repair)?;
        assert!(!c.blocked && c.service.unwrap().running);
        apply(&mut c, Uninstall)?;
        apply(&mut c, Uninstall)?;
        assert!(c.blocked && c.service.is_none());
        Ok(())
    }
    #[test]
    fn unverified_or_unhealthy_install_cannot_leave_a_running_service() {
        for mut c in [
            Fake {
                fail_install: true,
                ..Default::default()
            },
            Fake {
                fail_start: true,
                ..Default::default()
            },
            Fake {
                stop_early: true,
                ..Default::default()
            },
        ] {
            assert!(apply(&mut c, Install).is_err());
            assert!(c.blocked && c.service.is_none());
        }
    }
    #[test]
    fn failed_repair_rolls_back_and_a_failed_stop_is_explicit() {
        let prior = Registration {
            mode: Start::Manual,
            running: false,
        };
        let mut c = Fake {
            service: Some(prior),
            fail_start: true,
            ..Default::default()
        };
        assert!(
            apply(&mut c, Repair)
                .unwrap_err()
                .to_string()
                .contains("rolled back")
        );
        assert!(c.blocked && c.service == Some(prior));
        c.fail_stop = true;
        assert!(
            apply(&mut c, Repair)
                .unwrap_err()
                .to_string()
                .contains("administrator review")
        );
        assert!(c.blocked && c.service.unwrap().mode == Start::Disabled);
    }
}
