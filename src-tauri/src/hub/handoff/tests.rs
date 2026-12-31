use super::*;
use std::cell::{Cell, RefCell};

#[derive(Default)]
struct Memory {
    bytes: RefCell<Option<Vec<u8>>>,
    posts: RefCell<Vec<Value>>,
    fail_write: Cell<bool>,
}
impl Store for Memory {
    fn read(&self) -> Result<Option<Pending>> {
        Ok(self
            .bytes
            .borrow()
            .as_deref()
            .map(serde_json::from_slice)
            .transpose()?)
    }
    fn put(&self, p: &Pending) -> Result<()> {
        ensure!(!self.fail_write.get(), "synthetic store failure");
        self.bytes.replace(Some(serde_json::to_vec(p)?));
        Ok(())
    }
    fn erase(&self) -> Result<()> {
        self.bytes.replace(None);
        Ok(())
    }
}
impl Client for Memory {
    fn load(&self, _: &Path) -> Result<Option<Account>> {
        unreachable!()
    }
    fn store(&self, _: &Path, _: &Account) -> Result<()> {
        unreachable!()
    }
    fn erase(&self, _: &Path) -> Result<()> {
        unreachable!()
    }
    fn post(&self, _: &tauri::Url, op: &str, _: Option<&str>, payload: &Value) -> Result<Value> {
        assert_eq!(op, "request");
        let saved = self.read()?.unwrap();
        assert!(saved.uncertain);
        assert_eq!(saved.id()?, payload["requestId"].as_str().unwrap());
        let mut posts = self.posts.borrow_mut();
        posts.push(payload.clone());
        if posts.len() == 1 {
            bail!("synthetic dropped receipt")
        }
        Ok(
            json!({"id":"d".repeat(32),"kind":"new","work":"e".repeat(32),"status":"accepted","target":payload["target"]}),
        )
    }
}
fn fixture() -> (Account, Value, Value) {
    let a = Account {
        origin: LOCAL.into(),
        tunnel: true,
        name: "Test".into(),
        kind: "desktop".into(),
        id: "a".repeat(32),
        token: "z".repeat(43),
        capabilities: vec![],
        expires: 1_000_000_000,
    };
    let proposal = json!({"op":"request","requestId":uuid::Uuid::new_v4().to_string(),"title":"Fixture",
        "detail":"Private text","target":"b".repeat(32),"required":["test"],
        "reservation":{"project":"docs","resources":["example"]}});
    let snapshot = json!({"schema":3,"devices":[{"id":proposal["target"],"role":"worker","capabilities":["test"]}]});
    (a, proposal, snapshot)
}
#[test]
fn restarted_handoff_requires_review_and_replays_only_the_exact_payload() -> Result<()> {
    let root = Path::new("synthetic");
    let m = Memory::default();
    let (a, proposal, snapshot) = fixture();
    let id = proposal["requestId"].as_str().unwrap().to_owned();
    let mut first = Ticket::new(binding(root, &a), &snapshot);
    let old = first.proof.clone();
    assert!(
        first
            .handle(
                root,
                &a,
                &m,
                &m,
                &old,
                Action::Send {
                    proposal: proposal.clone()
                },
                1
            )
            .is_err()
    );
    assert!(!String::from_utf8(m.bytes.borrow().clone().unwrap())?.contains(&a.token));
    drop(first);
    let mut next = Ticket::new(binding(root, &a), &snapshot);
    let proof = next.proof.clone();
    let retry = || Action::Retry { id: id.clone() };
    let open = || Action::Open { id: id.clone() };
    assert!(next.handle(root, &a, &m, &m, &old, open(), 2).is_err());
    assert!(next.handle(root, &a, &m, &m, &proof, retry(), 2).is_err());
    assert_eq!(next.handle(root, &a, &m, &m, &proof, open(), 2)?, proposal);
    assert_eq!(m.posts.borrow().len(), 1);
    assert_eq!(
        next.handle(root, &a, &m, &m, &proof, retry(), 2)?["status"],
        "accepted"
    );
    assert!(m.read()?.is_none());
    assert!(next.handle(root, &a, &m, &m, &proof, retry(), 2).is_err());
    let posts = m.posts.borrow();
    assert_eq!(posts.len(), 2);
    assert_eq!(posts[0], posts[1]);
    Ok(())
}
#[test]
fn saved_handoff_is_private_bounded_and_rechecks_recipient_scope_and_access() -> Result<()> {
    let root = Path::new("synthetic");
    let m = Memory::default();
    let (mut a, proposal, snapshot) = fixture();
    let id = proposal["requestId"].as_str().unwrap().to_owned();
    let mut ticket = Ticket::new(binding(root, &a), &snapshot);
    let proof = ticket.proof.clone();
    let open = || Action::Open { id: id.clone() };
    let retry = || Action::Retry { id: id.clone() };
    let save = || Action::Save {
        proposal: proposal.clone(),
    };
    m.fail_write.set(true);
    assert!(
        ticket
            .handle(
                root,
                &a,
                &m,
                &m,
                &proof,
                Action::Send {
                    proposal: proposal.clone()
                },
                1
            )
            .is_err()
    );
    m.fail_write.set(false);
    let info = ticket.handle(root, &a, &m, &m, &proof, save(), 1)?;
    assert_eq!(
        info,
        json!({"id":id,"expires":1+RETAIN_MS,"uncertain":false})
    );
    assert!(ticket.handle(root, &a, &m, &m, &proof, save(), 1).is_err());
    a.token = "y".repeat(43);
    assert!(ticket.handle(root, &a, &m, &m, &proof, open(), 2).is_err());
    a.token = "z".repeat(43);
    assert!(
        ticket
            .handle(Path::new("other"), &a, &m, &m, &proof, open(), 2)
            .is_err()
    );
    for mut changed in [json!({"devices":[],"schema":3}), snapshot.clone()] {
        if !changed["devices"].as_array().unwrap().is_empty() {
            changed["schema"] = json!(2);
        }
        let mut restarted = Ticket::new(binding(root, &a), &changed);
        let stamp = restarted.proof.clone();
        restarted.handle(root, &a, &m, &m, &stamp, open(), 3)?;
        assert!(
            restarted
                .handle(root, &a, &m, &m, &stamp, retry(), 3)
                .is_err()
        );
    }
    assert!(
        ticket
            .handle(
                root,
                &a,
                &m,
                &m,
                &proof,
                Action::Delete { id: "other".into() },
                4
            )
            .is_err()
    );
    ticket.handle(root, &a, &m, &m, &proof, Action::Delete { id }, 4)?;
    assert!(m.read()?.is_none());
    ticket.handle(root, &a, &m, &m, &proof, save(), 5)?;
    assert!(current(&m, &binding(root, &a), 5 + RETAIN_MS)?.is_none());
    assert!(m.read()?.is_none());
    assert!(m.posts.borrow().is_empty());
    Ok(())
}
