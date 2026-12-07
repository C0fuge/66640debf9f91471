use std::{ffi::OsString, path::PathBuf};

#[cfg(target_os = "linux")]
pub(crate) const USAGE: &str = "Usage: contact-hub [--demo <rebuild-root> | --plugins-dir <absolute-path>] [--start-minimized] [--close-to-tray]";
#[cfg(not(target_os = "linux"))]
pub(crate) const USAGE: &str = "Usage: contact-hub [--demo <rebuild-root> | --plugins-dir <absolute-path>] [--start-minimized]";

#[derive(Default)]
pub(crate) struct Options {
    pub(crate) demo: Option<PathBuf>,
    pub(crate) plugins_dir: Option<PathBuf>,
    pub(crate) start_minimized: bool,
    #[cfg(target_os = "linux")]
    pub(crate) close_to_tray: bool,
}

impl Options {
    pub(crate) fn parse(args: impl IntoIterator<Item = OsString>) -> Option<Self> {
        let mut options = Self::default();
        let mut args = args.into_iter();
        while let Some(flag) = args.next() {
            match flag.to_str() {
                Some("--demo") if options.demo.is_none() && options.plugins_dir.is_none() => {
                    let root = args.next()?;
                    if root.is_empty() || root.as_encoded_bytes().starts_with(b"--") {
                        return None;
                    }
                    options.demo = Some(root.into());
                }
                Some("--plugins-dir")
                    if options.plugins_dir.is_none() && options.demo.is_none() =>
                {
                    let path = PathBuf::from(args.next()?);
                    if !path.is_absolute() {
                        return None;
                    }
                    options.plugins_dir = Some(path);
                }
                Some("--start-minimized") if !options.start_minimized => {
                    options.start_minimized = true;
                }
                #[cfg(target_os = "linux")]
                Some("--close-to-tray") if !options.close_to_tray => {
                    options.close_to_tray = true;
                }
                _ => return None,
            }
        }
        Some(options)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_plugins_are_explicit_and_never_used_for_demo() {
        let absolute = std::env::current_dir().unwrap().join("bundle/plugins");
        let selected = Options::parse(["--plugins-dir".into(), absolute.clone().into()]).unwrap();
        assert_eq!(selected.plugins_dir, Some(absolute.clone()));
        assert!(Options::parse(["--plugins-dir", "plugins"].map(OsString::from)).is_none());
        assert!(
            Options::parse([
                "--demo".into(),
                "repo".into(),
                "--plugins-dir".into(),
                absolute.into()
            ])
            .is_none()
        );
    }

    #[test]
    fn desktop_options_keep_demo_compatible_and_background_mode_opt_in() {
        let defaults = Options::parse([]).unwrap();
        assert!(defaults.demo.is_none());
        assert!(!defaults.start_minimized);
        #[cfg(target_os = "linux")]
        assert!(!defaults.close_to_tray);

        let demo =
            Options::parse(["--demo", "source tree", "--start-minimized"].map(OsString::from))
                .unwrap();
        assert_eq!(demo.demo, Some(PathBuf::from("source tree")));
        assert!(demo.start_minimized);

        #[cfg(target_os = "linux")]
        assert!(
            Options::parse(["--close-to-tray"].map(OsString::from))
                .unwrap()
                .close_to_tray
        );
        assert!(Options::parse(["--demo", "--start-minimized"].map(OsString::from)).is_none());
        assert!(
            Options::parse(["--start-minimized", "--start-minimized"].map(OsString::from))
                .is_none()
        );
    }
}
