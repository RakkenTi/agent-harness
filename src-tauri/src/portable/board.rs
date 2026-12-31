//! The board lives only in the desktop profile. Project folders are checked
//! for identity on every read and write, never used as board storage.
use super::*;
use crate::board::{BoardStore, Change, save};
use rusqlite::OptionalExtension;

struct ProfileBoard<'a> {
    db: &'a Connection,
    #[cfg_attr(not(unix), allow(dead_code))]
    profile: &'a Path,
}

impl BoardStore for ProfileBoard<'_> {
    fn authorize(&self, project: &str, chat: &str, permission: Option<i64>) -> Result<()> {
        // Portable grants are bound to immutable folder identities. Replacing
        // the folder registers a new project, never a new grant on the old ID.
        ensure!(permission.is_none(), "Reopen the project board.");
        let (folder, identity): (String, String) = self
            .db
            .query_row(
                "SELECT p.folder,p.identity FROM projects p JOIN chats c ON c.project=p.id
             WHERE p.id=? AND c.id=?",
                params![project, chat],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .context("Open a conversation in this project.")?;
        if project == "local" {
            ensure!(
                folder.is_empty() && identity.is_empty(),
                "Invalid notebook."
            );
            return Ok(());
        }
        #[cfg(unix)]
        ensure!(
            runner::folder(Path::new(&folder), self.profile)
                .is_ok_and(|pair| pair == (folder, identity)),
            "The folder is unavailable or has changed. Reopen it before using its board."
        );
        #[cfg(not(unix))]
        anyhow::bail!("Project boards require a validated folder.");
        #[cfg(unix)]
        Ok(())
    }

    fn cards(&self, project: &str) -> Result<Vec<Value>> {
        let mut stmt = self
            .db
            .prepare("SELECT body FROM board_cards WHERE project=? ORDER BY rowid DESC")?;
        Ok(stmt
            .query_map([project], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    fn record(&self, project: &str, kind: &str, key: &str) -> Result<Value> {
        match kind {
            "board" => self
                .db
                .query_row(
                    "SELECT body FROM board_cards WHERE project=? AND id=?",
                    params![project, key],
                    |row| row.get(0),
                )
                .optional()?
                .context("Choose an existing card in this project."),
            "messages" => {
                // Both local notes and sent questions are authored by the
                // user. Neither their text nor answers enter board records.
                let seq = key.parse::<i64>().context("Choose a chat message.")?;
                ensure!(seq > 0 && seq.to_string() == key, "Choose a chat message.");
                let source: String = self
                    .db
                    .query_row(
                        "SELECT m.chat FROM messages m JOIN chats c ON m.chat=c.id
                     WHERE c.project=? AND m.seq=? AND m.role IN ('user','note')",
                        params![project, seq],
                        |row| row.get(0),
                    )
                    .optional()?
                    .context("Choose your own message in this project.")?;
                Ok(json!({"project":project,"chat":source,"role":"user","revision":seq}))
            }
            _ => anyhow::bail!("This source is unavailable on this device."),
        }
    }

    fn store_card(&self, card: &Value) -> Result<()> {
        self.db.execute(
            "INSERT INTO board_cards(project,id,body) VALUES(?,?,?)
             ON CONFLICT(project,id) DO UPDATE SET body=excluded.body",
            params![card["project"].as_str(), card["id"].as_str(), card],
        )?;
        Ok(())
    }
}

impl Desk {
    pub(super) fn board(
        &mut self,
        profile: &Path,
        project: &str,
        chat: &str,
        change: Option<&Change>,
    ) -> Result<Vec<Value>> {
        let tx = self.db.transaction()?;
        let board = ProfileBoard { db: &tx, profile };
        match change {
            Some(change) => {
                save(&board, project, chat, change)?;
            }
            None => board.authorize(project, chat, None)?,
        }
        let cards = board.cards(project)?;
        tx.commit()?;
        Ok(cards)
    }
}

#[cfg(test)]
mod tests;
