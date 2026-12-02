use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("libraries", |table| {
            table
                .enumeration(
                    "status",
                    ["idle", "scanning", "grouping", "applying", "undoing", "ready", "error"],
                )
                .default("idle")
                .change();
        })
        .await?;

    tx.schema()
        .alter("batches", |table| {
            // Groups that apply left alone, so that it never takes every photo of one...
            table.big_integer("groups_skipped").default(0);
            table
                .enumeration(
                    "error_kind",
                    [
                        "interrupted",
                        "cancelled",
                        "files_failed",
                        "conflicts",
                        "library_not_found",
                        "not_authorized",
                        "not_responding",
                        "nothing_found",
                        "partly_found",
                        "albums_gone",
                        "failed",
                    ],
                )
                .nullable();
            table.json("problems").default("[]");
        })
        .await
}
