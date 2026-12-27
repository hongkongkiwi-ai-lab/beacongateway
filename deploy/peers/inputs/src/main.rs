//! Explicit one-shot input transfer for a file-key gateway. Never export OAuth sessions.
use anyhow::{ensure, Context, Result};
use beacongw_storage::{binding, FieldEncryptor, FileKeyProvider};
use rusqlite::{Connection, OpenFlags};
use std::{collections::BTreeMap, io::IsTerminal, path::PathBuf};

fn main() -> Result<()> {
    ensure!(
        !std::io::stdout().is_terminal(),
        "pipe directly to the peer agent"
    );
    let mut args = std::env::args().skip(1);
    let space = args.next().context("Space ID required")?;
    let server = args.next().context("server ID required")?;
    let dir = PathBuf::from(std::env::var("HOME")?)
        .join("Library/Application Support/BeaconGateway/state");
    let db =
        Connection::open_with_flags(dir.join("beacongw.db"), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let (id, data): (String, String) = db.query_row(
        "SELECT id,input_values FROM installed_servers WHERE space_id=? AND server_id=?",
        [&space, &server],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let key = FileKeyProvider::new(&dir)?
        .get_existing_key()?
        .context("file key unavailable")?;
    let fields = FieldEncryptor::new(&key)?;
    fields.require_bound();
    let plain = fields.decrypt_bound(&data, &binding::installed_server("input_values", &id))?;
    let values: BTreeMap<String, String> = serde_json::from_str(&plain)?;
    let mut selected = BTreeMap::new();
    for name in args {
        selected.insert(
            name.clone(),
            values.get(&name).context("requested input missing")?,
        );
    }
    ensure!(!selected.is_empty(), "name each input to share");
    serde_json::to_writer(std::io::stdout().lock(), &selected)?;
    Ok(())
}
