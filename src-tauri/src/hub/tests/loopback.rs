//! Synthetic loopback only. The launcher binds the port before issuing the
//! two one-use invites on stdin. No native credential store is opened.
use super::*;

struct Device {
    memory: Fixture,
    root: PathBuf,
}

impl Client for Device {
    fn load(&self, root: &Path) -> Result<Option<Account>> {
        self.memory.load(root)
    }
    fn store(&self, root: &Path, account: &Account) -> Result<()> {
        self.memory.store(root, account)
    }
    fn erase(&self, root: &Path) -> Result<()> {
        self.memory.erase(root)
    }
    fn post(
        &self,
        url: &tauri::Url,
        op: &str,
        token: Option<&str>,
        payload: &Value,
    ) -> Result<Value> {
        ensure!(
            url.as_str() == "http://127.0.0.1:18765/",
            "Fixture origin changed."
        );
        ensure!(matches!(
            op,
            "enroll"
                | "sync"
                | "request"
                | "respond"
                | "claim"
                | "progress"
                | "logout"
                | "state"
                | "transfer"
        ));
        ensure!(token.is_none() == (op == "enroll"));
        Native.post(url, op, token, payload)
    }
}

fn scope(resource: &str) -> Value {
    json!({"project":"fixture","resources":[resource]})
}

impl Device {
    fn send(&self, data: Value) -> Result<Value> {
        let answer = process(&self.root, serde_json::from_value(data)?, self)?;
        if let Some(account) = self.load(&self.root)? {
            ensure!(
                !answer.to_string().contains(&account.token),
                "Token in public response."
            );
        }
        Ok(answer)
    }
    fn pair(kind: &str, invites: &Value) -> Result<Self> {
        let device = Self {
            memory: Fixture::new(),
            root: PathBuf::from(format!("in-memory-fixture-{kind}")),
        };
        let receipt = device.send(json!({"op":"pair","origin":LOCAL,"tunnel":true,"kind":kind,
            "name":format!("Synthetic {kind}"),"code":invites[kind],"capabilities":["fixture"]}))?;
        ensure!(receipt["paired"] == true && receipt.get("token").is_none());
        let snapshot = device.sync()?;
        ensure!(snapshot["schema"] == 3 && snapshot["self"]["id"] == receipt["id"]);
        Ok(device)
    }
    fn sync(&self) -> Result<Value> {
        self.send(json!({"op":"sync","status":"idle","capacity":2,"capabilities":["fixture"]}))
    }
    fn propose(&self, recipient: &Device, alias: &str) -> Result<Value> {
        let proposal = json!({"op":"request","title":"Synthetic check","detail":"No job execution",
            "required":["fixture"],"requestId":uuid::Uuid::new_v4().to_string(),
            "target":recipient.send(json!({"op":"local"}))?["id"],"reservation":scope(alias)});
        let receipt = self.send(proposal.clone())?;
        ensure!(self.send(proposal)?["id"] == receipt["id"]);
        ensure!(receipt["status"] == "pending");
        Ok(receipt)
    }
    fn work(&self, offer: &Value) -> Result<Value> {
        self.sync()?["work"]
            .as_array()
            .context("Missing work")?
            .iter()
            .find(|w| w["id"] == offer["work"])
            .cloned()
            .context("Offer unavailable")
    }
    fn accept(&self, offer: &Value, alias: &str) -> Result<Value> {
        self.send(json!({"op":"respond","request":offer["id"],"decision":"accept","reservation":scope(alias)}))
    }
    fn claim(&self, offer: &Value, alias: &str) -> Result<Value> {
        let queued = self.work(offer)?;
        ensure!(queued["status"] == "queued" && queued["resources"] == json!([alias]));
        let fence = queued["fence"]
            .as_u64()
            .context("Missing reservation fence")?;
        let claim = |revision: u64| {
            self.send(json!({"op":"claim","work":offer["work"],
            "reservation":scope(alias),"fence":revision}))
        };
        conflict(claim(fence + 1))?;
        let grant = claim(fence)?;
        ensure!(
            grant["fence"] == fence + 1 && grant["remainingMs"].as_u64().is_some_and(|ms| ms > 0)
        );
        Ok(grant)
    }
    fn progress(&self, grant: &Value, status: &str, done: u8) -> Result<Value> {
        self.send(
            json!({"op":"progress","work":grant["id"],"fence":grant["fence"],"status":status,
            "progress":done,"tokens":0,"summary":"Fixture only"}),
        )
    }
    #[cfg(windows)]
    fn share_edit(&self, peer: &Device) -> Result<()> {
        let sync = |d: &Device| {
            d.send(json!({"op":"sync","writeProtocol":1,
            "status":"idle","capabilities":["fixture","edit"],"capacity":2}))
        };
        let owner = sync(self)?["self"]["id"].clone();
        sync(peer)?;
        let scope = json!({"project":"edited","resources":[]});
        let offer = peer.send(json!({"op":"request","access":"write","reservation":scope,
            "title":"Review local edit","detail":"Disposable folder","required":["edit"],
            "target":owner,"requestId":uuid::Uuid::new_v4().to_string()}))?;
        let current = || -> Result<Value> {
            sync(self)?["work"]
                .as_array()
                .context("Missing work")?
                .iter()
                .find(|w| w["id"] == offer["work"])
                .cloned()
                .context("Missing edit")
        };
        self.send(
            json!({"op":"respond","decision":"accept","request":offer["id"],
            "reservation":scope,"access":"write","fence":current()?["fence"]}),
        )?;
        let grant = self.send(json!({"op":"claim","access":"write","work":offer["work"],
            "reservation":scope,"fence":current()?["fence"]}))?;
        self.progress(&grant, "complete", 100)?;
        sync::tests::review_loopback(
            (
                &self.load(&self.root)?.context("Source disconnected")?,
                self,
            ),
            (
                &peer.load(&peer.root)?.context("Recipient disconnected")?,
                peer,
            ),
            &grant,
        )
    }
    fn logout(&self) -> Result<()> {
        ensure!(self.send(json!({"op":"logout"}))?["paired"] == false);
        ensure!(self.load(&self.root)?.is_none() && self.sync().is_err());
        Ok(())
    }
}

fn conflict(result: Result<Value>) -> Result<()> {
    match result {
        Err(error) if error.to_string().starts_with("Work or access changed.") => Ok(()),
        _ => bail!("Expected an HTTP 409 conflict."),
    }
}

#[test]
#[ignore = "Run only through the isolated Python loopback launcher"]
fn native_private_hub() -> Result<()> {
    ensure!(
        std::env::var("HARNESS_LOOPBACK_FIXTURE").as_deref() == Ok("synthetic-v3"),
        "Use the isolated loopback launcher."
    );
    let invites: Value = serde_json::from_reader(std::io::stdin().lock())?;
    let desktop = Device::pair("desktop", &invites)?;
    let laptop = Device::pair("laptop", &invites)?;
    let identity = |d: &Device| d.send(json!({"op":"local"}));
    ensure!(identity(&desktop)?["id"] != identity(&laptop)?["id"]);
    let art = laptop.propose(&desktop, "art")?;
    ensure!(laptop.sync()?["work"] == json!([]));
    let icon = desktop.propose(&laptop, "art/icon")?;
    let docs = desktop.propose(&laptop, "docs")?;
    conflict(desktop.accept(&art, "other"))?;
    desktop.accept(&art, "art")?;
    conflict(laptop.accept(&icon, "art/icon"))?;
    let grant = desktop.claim(&art, "art")?;
    ensure!(laptop.progress(&grant, "complete", 100).is_err());
    ensure!(desktop.progress(&grant, "paused", 20)?["reported"] == 1);
    ensure!(laptop.work(&icon)?["blockedReason"] == "Overlapping work already reserved");
    laptop.accept(&docs, "docs")?;
    let second = laptop.claim(&docs, "docs")?;
    ensure!(laptop.progress(&second, "working", 50)?["progress"] == 50);
    ensure!(desktop.work(&art)?["progress"] == 20);
    laptop.progress(&second, "complete", 100)?;
    conflict(laptop.accept(&icon, "art/icon"))?;
    desktop.progress(&grant, "complete", 100)?;
    ensure!(desktop.progress(&grant, "working", 40).is_err());
    ensure!(laptop.work(&icon)?["blockedReason"] == "");
    #[cfg(windows)]
    desktop.share_edit(&laptop)?;
    laptop.accept(&icon, "art/icon")?;
    let last = laptop.claim(&icon, "art/icon")?;
    laptop.send(json!({"op":"sync","status":"idle","capabilities":[]}))?;
    ensure!(!lease_valid(
        &laptop.root,
        last["id"].as_str().unwrap(),
        last["fence"].as_u64().unwrap()
    ));
    laptop.sync()?;
    ensure!(laptop.progress(&last, "working", 5).is_err());
    laptop.logout()?;
    ensure!(!lease_valid(
        &laptop.root,
        last["id"].as_str().unwrap(),
        last["fence"].as_u64().unwrap()
    ));
    desktop.logout()
}
