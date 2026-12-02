use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("groups", |table| {
            table.id();
            table.foreign_id("library_id").constrained().cascade_on_delete();
            table.enumeration("kind", ["burst", "duplicate"]);
            // Its foreign key is added once `photos` exists...
            table.foreign_id("best_photo_id").nullable();
            table.integer("size");
            table.timestamps();

            table.index("library_id");
            table.index("best_photo_id");
        })
        .await
}
