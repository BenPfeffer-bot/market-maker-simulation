//! Where the models of the voices are.
//!
//! Looked for, one file at a time, in the folder of the settings, in `INFL_VOICES_DIR`, then in
//! `data/voices` above the current directory, above the executable and above the sources it was
//! built from: the app finds them wherever it is started.

use std::path::{Path, PathBuf};

/// Environment variable that names the folder.
pub const VAR: &str = "INFL_VOICES_DIR";
/// In the workspace.
const IN_WORKSPACE: &str = "data/voices";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Voices {
    roots: Vec<PathBuf>,
}

impl Voices {
    /// `setting`: the folder of the settings.
    pub fn standard(setting: Option<&Path>) -> Self {
        let env = std::env::var_os(VAR).map(PathBuf::from);
        let starts = [
            std::env::current_dir().ok(),
            std::env::current_exe().ok(),
            Some(PathBuf::from(env!("CARGO_MANIFEST_DIR"))),
        ];
        Self::look(setting, env.as_deref(), starts.into_iter().flatten())
    }

    /// The same, with everything given.
    pub fn look(
        setting: Option<&Path>,
        env: Option<&Path>,
        starts: impl IntoIterator<Item = PathBuf>,
    ) -> Self {
        let mut roots: Vec<PathBuf> = Vec::new();
        let named = [setting, env].into_iter().flatten();
        let named = named.filter(|p| !p.as_os_str().is_empty());
        let mut add = |p: PathBuf| {
            if p.is_dir() && !roots.contains(&p) {
                roots.push(p);
            }
        };
        named.for_each(|p| add(p.to_path_buf()));
        for start in starts {
            start.ancestors().for_each(|a| add(a.join(IN_WORKSPACE)));
        }
        Self { roots }
    }

    /// `file` (an absolute path, or one in a folder of the voices), if it is there.
    pub fn find(&self, file: impl AsRef<Path>) -> Option<PathBuf> {
        let file = file.as_ref();
        if file.is_absolute() {
            return file.exists().then(|| file.to_path_buf());
        }
        self.roots.iter().map(|r| r.join(file)).find(|p| p.exists())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own, removed at the end.
    struct Tmp(PathBuf);
    impl Tmp {
        fn new(name: &str) -> Self {
            let p = std::env::temp_dir().join(format!("infl-home-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        fn file(&self, path: &str) -> PathBuf {
            let p = self.0.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, "x").unwrap();
            p
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn models_are_found_from_anywhere_in_the_workspace() {
        let t = Tmp::new("workspace");
        let model = t.file("data/voices/a.onnx");
        for start in ["", "crates/x", "target/release/infl-app", ".worktrees/w"] {
            let v = Voices::look(None, None, [t.0.join(start)]);
            assert_eq!(v.find("a.onnx"), Some(model.clone()), "{start}");
            assert_eq!(v.find("b.onnx"), None);
        }
        assert_eq!(Voices::look(None, None, []).find("a.onnx"), None);
        assert_eq!(Voices::look(None, None, []).find(&model), Some(model));
    }

    #[test]
    fn the_settings_then_the_variable_then_the_workspace() {
        let t = Tmp::new("order");
        let (set, var) = (t.0.join("set"), t.0.join("var"));
        let in_workspace = t.file("data/voices/a.onnx");
        let only_there = t.file("data/voices/b.onnx");
        let look = || Voices::look(Some(&set), Some(&var), [t.0.clone()]);
        assert_eq!(look().find("a.onnx"), Some(in_workspace));
        let by_var = t.file("var/a.onnx");
        assert_eq!(look().find("a.onnx"), Some(by_var));
        let by_setting = t.file("set/a.onnx");
        assert_eq!(look().find("a.onnx"), Some(by_setting));
        // One file at a time: what is not in the first is in the next.
        assert_eq!(look().find("b.onnx"), Some(only_there));
        // An empty setting is none.
        let v = Voices::look(Some(Path::new("")), None, []);
        assert_eq!(v, Voices::default());
    }
}
