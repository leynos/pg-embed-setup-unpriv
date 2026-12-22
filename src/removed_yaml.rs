//! Refuses a YAML configuration file that 0.9.0 would have loaded.
//!
//! This build does not read YAML, and automatic discovery then skips a YAML
//! file without saying so. A project upgrading from 0.9.0 would silently get
//! the defaults, or a lower-ranked file, instead of its own settings.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use ortho_config::{ConfigDiscovery, EnvSource, load_config_file};

use crate::observability::LOG_TARGET;

/// The names 0.9.0 tried beside `pg/config.toml`, in its order.
const VARIANTS: [&str; 4] = ["json", "json5", "yaml", "yml"];

/// Returns the YAML file 0.9.0 would have loaded and this build cannot.
///
/// `None` when 0.9.0 would have loaded no file or another one, and when another
/// dependency has enabled the YAML parser, so that the file is read after all.
///
/// A file that fails to load is passed over with a debug event and no error:
/// this only asks which file 0.9.0 would have read. The real loader runs next
/// and applies its own rules for which failures to report.
pub(crate) fn unread_yaml(env: Arc<dyn EnvSource>) -> Option<PathBuf> {
    let discovery = ConfigDiscovery::builder("pg")
        .env_var("PG_CONFIG_PATH")
        .dotfile_name(".pg.toml")
        .env_source(env)
        .build();
    for candidate in in_the_order_of_0_9_0(discovery.candidates()) {
        match load_config_file(&candidate) {
            Ok(Some(_)) => return None,
            Err(_) if has_extension(&candidate, &["yaml", "yml"]) => return Some(candidate),
            // With its parser off, a JSON or JSON5 file cannot be judged, and
            // 0.9.0 would have read a valid one first, so stay quiet. With the
            // parser on the file is unparsable, which 0.9.0 passed over.
            Err(_) if !cfg!(feature = "json5") && has_extension(&candidate, &["json", "json5"]) => {
                return None;
            }
            // 0.9.0 passed over an unparsable file too.
            Err(error) => tracing::debug!(
                target: LOG_TARGET,
                path = %candidate.display(),
                %error,
                "passed over a configuration file while looking for YAML"
            ),
            Ok(None) => {}
        }
    }
    None
}

/// Adds the format variants 0.9.0 tried: after each base's `pg/config.toml`
/// and dotfile.
fn in_the_order_of_0_9_0(candidates: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut ordered = Vec::new();
    let mut pending = Vec::new();
    for candidate in candidates {
        let is_dotfile = candidate.file_name().is_some_and(|name| name == ".pg.toml");
        if !is_dotfile {
            ordered.append(&mut pending);
        }
        let variants = candidate
            .ends_with("pg/config.toml")
            .then(|| VARIANTS.map(|extension| candidate.with_extension(extension)));
        ordered.push(candidate);
        if is_dotfile {
            ordered.append(&mut pending);
        }
        pending.extend(variants.into_iter().flatten());
    }
    ordered.append(&mut pending);
    ordered
}

/// Whether `path` ends in one of `extensions`, in any case.
fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(|found| found.to_str())
        .is_some_and(|found| extensions.iter().any(|e| found.eq_ignore_ascii_case(e)))
}

#[cfg(test)]
mod tests {
    //! The candidate order and extension test, without touching the filesystem.

    use std::path::{Path, PathBuf};

    use proptest::prelude::*;
    use rstest::rstest;

    use super::{VARIANTS, has_extension, in_the_order_of_0_9_0};

    /// Candidate lists as discovery shapes them: a distinct directory per entry.
    fn candidates() -> impl Strategy<Value = Vec<PathBuf>> {
        let name = prop_oneof![
            Just("pg/config.toml"),
            Just(".pg.toml"),
            Just("selected.toml"),
        ];
        prop::collection::vec(name, 0..8).prop_map(|names| {
            names
                .into_iter()
                .enumerate()
                .map(|(index, file)| Path::new(&format!("base{index}")).join(file))
                .collect()
        })
    }

    proptest! {
        #[test]
        fn variants_are_added_after_their_config_and_nothing_else_changes(input in candidates()) {
            let ordered = in_the_order_of_0_9_0(input.clone());

            let kept: Vec<_> = ordered.iter().filter(|path| input.contains(path)).cloned().collect();
            prop_assert_eq!(&kept, &input, "nothing dropped, duplicated or reordered");

            let configs = input.iter().filter(|path| path.ends_with("pg/config.toml")).count();
            prop_assert_eq!(ordered.len(), input.len() + configs * VARIANTS.len());

            for (index, config) in input.iter().enumerate() {
                if !config.ends_with("pg/config.toml") {
                    continue;
                }
                // A dotfile that follows still outranks the variants.
                let dotfile = input
                    .get(index + 1)
                    .filter(|next| next.file_name().is_some_and(|found| found == ".pg.toml"));
                let last = dotfile.unwrap_or(config);
                let found: Vec<_> = ordered
                    .iter()
                    .skip_while(|path| *path != last)
                    .skip(1)
                    .take(VARIANTS.len())
                    .cloned()
                    .collect();
                let expected = VARIANTS.map(|extension| config.with_extension(extension)).to_vec();
                prop_assert_eq!(found, expected);
            }
        }
    }

    #[rstest]
    #[case::exact("config.yaml", true)]
    #[case::short("config.yml", true)]
    #[case::upper_case("config.YAML", true)]
    #[case::other_format("config.toml", false)]
    #[case::no_extension("yaml", false)]
    #[case::dotfile_without_extension(".yaml", false)]
    fn extension_is_matched_in_any_case(#[case] path: &str, #[case] expected: bool) {
        assert_eq!(has_extension(Path::new(path), &["yaml", "yml"]), expected);
    }
}
