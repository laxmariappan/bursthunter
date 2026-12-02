//! Runs the Photos scripts. A service, so that tests put a fake runner in its place.

use std::io::{self, ErrorKind};
use std::sync::Arc;

use bursthunter_engine::photos_albums::{Osascript, Script, ScriptOutput, ScriptRunner};
use laravel::config::Section;
use laravel::container::singleton;

use crate::config::photos::PhotosAutomationConfig;

pub type Runner = Arc<dyn ScriptRunner + Send + Sync>;

pub struct PhotosAutomation {
    runner: Runner,
}

impl PhotosAutomation {
    pub fn new(runner: impl ScriptRunner + Send + Sync + 'static) -> Self {
        Self {
            runner: Arc::new(runner),
        }
    }

    /// Runs nothing: every script fails.
    pub fn unavailable() -> Self {
        Self::new(Unavailable)
    }

    pub fn runner(&self) -> Runner {
        Arc::clone(&self.runner)
    }
}

#[singleton]
async fn photos_automation(config: Section<PhotosAutomationConfig>) -> laravel::Result<PhotosAutomation> {
    let osascript = config.enabled.then(Osascript::find).flatten();
    Ok(osascript.map_or_else(PhotosAutomation::unavailable, PhotosAutomation::new))
}

struct Unavailable;

impl ScriptRunner for Unavailable {
    fn run(&self, _script: &Script) -> io::Result<ScriptOutput> {
        Err(io::Error::new(
            ErrorKind::Unsupported,
            "Photos automation is not available",
        ))
    }
}
