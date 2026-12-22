use super::BookProgress;
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{SqlArg, SqlExec, SqlRuntime, StoreDatastore};
use anyhow::{Result, anyhow};
use std::collections::HashMap;
use volt_model::identity::ids::{LibraryId, UserId};

#[derive(Clone)]
pub(crate) struct BookProgressStore {
    datastore: StoreDatastore,
}

impl std::fmt::Debug for BookProgressStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("BookProgressStore").finish_non_exhaustive()
    }
}

impl BookProgressStore {
    pub(crate) fn new(datastore: StoreDatastore) -> Self {
        Self { datastore }
    }

    /// Every place this person has kept, by book.
    pub(crate) fn all(&self, user: UserId) -> Result<HashMap<String, BookProgress>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::fetch_all(
                datastore.read_exec(),
                "
                SELECT book_id, locator, fraction, finished, speed, updated_at_ms
                  FROM book_progress
                 WHERE user_id = {}
                ",
                &[SqlArg::Text(user.to_string())],
            )
            .await?
            .iter()
            .map(|row| {
                Ok((
                    row.text("book_id")?,
                    BookProgress {
                        locator: row.text("locator")?,
                        fraction: row.opt_f64("fraction")?.ok_or_else(|| anyhow!("no fraction"))?,
                        finished: row.bool("finished")?,
                        speed: row.opt_f64("speed")?,
                        updated_at_ms: row.i64("updated_at_ms")?,
                    },
                ))
            })
            .collect()
        })
    }

    pub(crate) fn save(
        &self,
        user: UserId,
        library: LibraryId,
        book: &str,
        progress: &BookProgress,
    ) -> Result<()> {
        let args = vec![
            SqlArg::Text(user.to_string()),
            SqlArg::Text(book.to_owned()),
            SqlArg::Text(library.to_string()),
            SqlArg::Text(progress.locator.clone()),
            SqlArg::F64(progress.fraction),
            SqlArg::Bool(progress.finished),
            SqlArg::OptF64(progress.speed),
            SqlArg::I64(progress.updated_at_ms),
        ];
        self.write(
            "save_book_progress",
            "
            INSERT INTO book_progress (
                user_id, book_id, library_root_id, locator, fraction, finished, speed, updated_at_ms
            ) VALUES ({}, {}, {}, {}, {}, {}, {}, {})
            ON CONFLICT(user_id, book_id) DO UPDATE SET
                locator = excluded.locator,
                fraction = excluded.fraction,
                finished = excluded.finished,
                speed = excluded.speed,
                updated_at_ms = excluded.updated_at_ms
            ",
            args,
        )
    }

    pub(crate) fn forget(&self, user: UserId, book: &str) -> Result<()> {
        self.write(
            "forget_book_progress",
            "DELETE FROM book_progress WHERE user_id = {} AND book_id = {}",
            vec![SqlArg::Text(user.to_string()), SqlArg::Text(book.to_owned())],
        )
    }

    fn write(&self, name: &'static str, sql: &'static str, args: Vec<SqlArg>) -> Result<()> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, name, move |tx| {
                let args = args.clone();
                Box::pin(async move {
                    SqlRuntime::execute(SqlExec::Tx(tx), sql, &args).await?;
                    Ok(())
                })
            })
            .await
        })
    }
}
