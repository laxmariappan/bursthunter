//! The web server and the queue worker are two processes on one SQLite file.

use app::models::{Decision, Group, Library, LibraryStatus, Photo};
use laravel::db;
use laravel::db::sqlx::Sqlite;
use laravel::model::update;
use laravel::task;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;

#[laravel::test(app = app::testing::create_on_a_database_file)]
async fn a_decision_waits_while_another_process_is_writing(app: Application) -> laravel::Result<()> {
    app.command("migrate").await.assert_successful();
    let mut library = Library::factory().create().await?;
    update!(library {
        status: LibraryStatus::Ready
    })
    .await?;
    let group = Group::factory().for_(Group::library, &library).create().await?;
    let mut photo = Photo::factory().for_(Photo::library, &library).create().await?;
    update!(photo {
        group_id: group.id,
        decision: Decision::Keep
    })
    .await?;

    // The queue worker: a connection of its own, in the middle of a write such as saving a scan.
    let worker = db::manager()
        .connect(db::manager().configuration("sqlite")?)?
        .typed::<Sqlite>()?;
    let mut writing = worker.begin().await?;
    writing.query("UPDATE libraries SET name = name").update().await?;

    let (response, committed) = tokio::join!(
        app.post(format!("/photos/{}/decision", photo.id))
            .from("/")
            .form([("decision", "reject")]),
        async {
            task::sleep(500.milliseconds()).await;
            writing.commit().await
        },
    );

    committed?;
    response.assert_redirect_back_without_errors();
    assert_eq!(Photo::find_or_fail(photo.id).await?.decision, Decision::Reject);

    Ok(())
}
