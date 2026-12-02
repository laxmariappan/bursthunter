use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("libraries", |table| {
            table.id();
            table.enumeration("kind", ["folder", "apple_photos"]);
            table.text("path").unique();
            table.string("name");
            table.integer("burst_gap_secs").default(2);
            table.integer("similar_threshold").default(10);
            table
                .enumeration("status", ["idle", "scanning", "grouping", "ready", "error"])
                .default("idle");
            table.big_integer("progress_done").default(0);
            table.big_integer("progress_total").default(0);
            table.big_integer("not_downloaded_count").default(0);
            table.big_integer("hidden_count").default(0);
            table.big_integer("unsupported_count").default(0);
            table.big_integer("problem_count").default(0);
            table.text("error").nullable();
            table.timestamps();
        })
        .await
}
