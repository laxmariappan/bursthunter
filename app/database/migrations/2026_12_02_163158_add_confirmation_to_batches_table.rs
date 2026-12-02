use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("batches", |table| {
            table.string("rejects_fingerprint").nullable();
            table.boolean("dismissed").default(false);
        })
        .await
}
