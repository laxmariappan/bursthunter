use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("libraries", |table| {
            table
                .enumeration(
                    "error_kind",
                    ["permission_denied", "not_found", "unsupported", "busy", "failed"],
                )
                .nullable();
        })
        .await
}
