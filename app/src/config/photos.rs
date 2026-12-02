use std::path::Path;

use laravel::config::Section;

/// Only used to suggest where the Photos library usually is. Nothing there is touched until the user adds it.
#[derive(Clone, Section)]
pub struct PhotosDefaults {
    #[env("HOME")]
    pub home: Option<String>,
}

impl PhotosDefaults {
    pub fn library_path(&self) -> Option<String> {
        let home = Path::new(self.home.as_deref()?);
        if !home.is_absolute() {
            return None;
        }
        home.join("Pictures/Photos Library.photoslibrary")
            .to_str()
            .map(str::to_owned)
    }
}
