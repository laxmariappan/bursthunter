use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("batches", |table| {
            table.id();
            table.foreign_id("library_id").constrained().cascade_on_delete();
            table
                .enumeration("status", ["applying", "applied", "partial", "undone"])
                .default("applying");
            // Folder libraries...
            table.text("manifest_path").nullable();
            // Apple Photos libraries...
            table.json("albums").default("[]");
            table.big_integer("files_moved").default(0);
            table.big_integer("bytes_moved").default(0);
            table.big_integer("files_failed").default(0);
            table.text("error").nullable();
            table.timestamp("undone_at").nullable();
            table.timestamps();

            table.index("library_id");
        })
        .await
}
