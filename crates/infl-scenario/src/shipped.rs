//! Where the files that come with the program are: scenarios, fixings, configuration.
//!
//! From the repository they are in the current directory. From a package they are next to the
//! executable, wherever it is started from.

use std::path::{Path, PathBuf};

/// `file` (relative) as it is if it is in the current directory, else the one in the folder of
/// the executable if it is there, else as it is, so that an error names what was looked for.
pub fn shipped(file: &str) -> PathBuf {
    // A link to the executable is followed: the files are next to the real one.
    let exe = std::env::current_exe().and_then(|p| p.canonicalize()).ok();
    look(Path::new(file), exe.as_deref().and_then(Path::parent))
}

fn look(file: &Path, beside: Option<&Path>) -> PathBuf {
    if file.exists() {
        return file.to_path_buf();
    }
    match beside.map(|d| d.join(file)) {
        Some(p) if p.exists() => p,
        _ => file.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_current_directory_then_the_folder_of_the_executable() {
        let dir = std::env::temp_dir().join(format!("infl-shipped-{}", std::process::id()));
        let beside = dir.join("only-in-the-package");
        std::fs::create_dir_all(&beside).unwrap();
        let file = Path::new("only-in-the-package");
        assert_eq!(look(file, Some(&dir)), beside);
        // Nowhere: the name that was asked for.
        assert_eq!(look(file, None), file);
        assert_eq!(look(Path::new("nowhere"), Some(&dir)), Path::new("nowhere"));
        // Tests run in the folder of the crate: what is here is taken first.
        let here = Path::new("Cargo.toml");
        std::fs::write(dir.join(here), "").unwrap();
        assert_eq!(look(here, Some(&dir)), here);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
