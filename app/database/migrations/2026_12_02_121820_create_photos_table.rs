use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("photos", |table| {
            table.id();
            table.foreign_id("library_id").constrained().cascade_on_delete();
            // The relative path in a folder, the asset UUID in Apple Photos...
            table.text("source_key");
            table.text("asset_uuid").nullable();
            table.big_integer("asset_modified_at_ms").nullable();
            table
                .enumeration("file_kind", ["original", "derivative"])
                .default("original");
            table.text("rel_path");
            table.big_integer("size_bytes");
            table.big_integer("mtime_nanos");
            table.big_integer("captured_at_ms");
            table.enumeration("time_source", ["exif", "mtime", "asset"]);
            table.integer("width");
            table.integer("height");
            table.char("content_hash").length(64);
            table.char("phash").length(16);
            table.text("signature");
            table.double("sharpness");
            table.double("exposure_penalty");
            table.double("score").nullable();
            table.foreign_id("group_id").nullable().constrained().null_on_delete();
            table
                .enumeration("decision", ["none", "keep", "reject"])
                .default("none");
            table
                .foreign_id("moved_batch_id")
                .nullable()
                .references("batches")
                .null_on_delete();
            table.timestamps();

            table.unique(["library_id", "source_key"]);
            table.index(["library_id", "captured_at_ms"]);
            table.index(["library_id", "decision"]);
            table.index("group_id");
            table.index("moved_batch_id");
        })
        .await?;

    tx.schema()
        .alter("groups", |table| {
            table
                .foreign(["best_photo_id"])
                .references("photos", ["id"])
                .null_on_delete();
        })
        .await
}
