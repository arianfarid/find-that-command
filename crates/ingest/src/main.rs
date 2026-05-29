use fastembed::{EmbeddingModel, InitOptions, TextEmbedding};
use rusqlite::{Connection, Result, ffi::sqlite3_auto_extension};
use sqlite_vec::sqlite3_vec_init;
use zerocopy::IntoBytes;

const DB_NAME: &str = "clinls.db";
fn main() -> Result<()> {
    unsafe {
        sqlite3_auto_extension(Some(std::mem::transmute(sqlite3_vec_init as *const ())));
    }

    let db_dir = dirs::home_dir()
        .expect("could not find home dir")
        .join(DB_NAME);

    let db = Connection::open(db_dir)?;

    db.execute(
        "CREATE TABLE IF NOT EXISTS commands_history (
            id INTEGER PRIMARY KEY,
            created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
            command TEXT UNIQUE
        )",
        (),
    )?;

    db.execute(
        "CREATE VIRTUAL TABLE IF NOT EXISTS fts_commands_history using fts5(
            command, content='commands_history', content_rowid='id'
        )",
        (),
    )?;

    db.execute(
        "INSERT INTO fts_commands_history (rowid, command) SELECT rowid, command FROM commands_history",
        (),
    )?;

    db.execute(
        "CREATE VIRTUAL TABLE IF NOT EXISTS vec_commands_history USING vec0(
            embedding float[384]
        )",
        (),
    )?;

    let command = std::env::args().skip(1).collect::<Vec<_>>().join(" ");
    db.execute(
        "INSERT OR IGNORE INTO commands_history (command) VALUES (?)",
        [&command],
    )?;
    if db.changes() == 0 {
        return Ok(());
    }
    let rowid = db.last_insert_rowid();

    db.execute(
        "INSERT INTO fts_commands_history (rowid, command) VALUES (?, ?)",
        rusqlite::params![rowid, &command],
    )?;
    let cache_dir = dirs::home_dir()
        .expect("could not find home dir")
        .join(".cache/fastembed");
    let mut model = TextEmbedding::try_new(
        InitOptions::new(EmbeddingModel::AllMiniLML6V2).with_cache_dir(cache_dir),
    )
    .expect("could not download");

    let embedding = model.embed(vec![command], None).expect("Could not embed");
    let bytes = embedding[0].as_bytes();
    db.execute(
        "INSERT INTO vec_commands_history (rowid, embedding) VALUES (?, ?)",
        rusqlite::params![rowid, bytes],
    )?;
    Ok(())
}
