//! Looking for security flaws reported in what is kept.

use std::path::Path;

use applib_sources::flaws::{Asked, exploited, look, mark};
use applib_types::flaws::{AppFlaws, Security, VersionFlaws, product_problem};
use applib_types::{App, LibraryView, Media, Role};

use crate::{Error, Program, Result, Say, newest_first, put_in_order, when};

/// An answer younger than this is not asked for again when everything is checked.
const FRESH: u64 = 20 * 3600;
/// For how long a report nobody has looked into, and that names no version, is shown.
const RECENT: u64 = 365 * 24 * 3600;

/// How a problem with CISA starts.
const CISA: &str = "CISA: ";

/// The repository an address on GitHub is in.
fn repo(url: &str) -> Option<String> {
    let mut path = url
        .strip_prefix("https://github.com/")
        .or_else(|| url.strip_prefix("https://www.github.com/"))?
        .split(['/', '?', '#']);
    let owner = path.next().filter(|p| !p.is_empty())?;
    let name = path.next()?;
    let name = name.strip_suffix(".git").unwrap_or(name);
    (!name.is_empty()).then(|| format!("https://github.com/{owner}/{name}"))
}

impl Program {
    /// Looks for reported flaws in every version kept, or in those of one application, and
    /// in the newest version the last scan found. What is found is kept as it comes.
    pub fn check(&self, only: Option<&App>, say: Say<'_>) -> Result<Security> {
        let apps = match only {
            Some(a) => vec![a.clone()],
            None => self.library.apps()?.0,
        };
        let before = self.library.security()?.unwrap_or_default();
        let scan = self.library.scan().ok().flatten().unwrap_or_default();
        let fresh = when::ago(FRESH);
        let mut left = Vec::new();
        // Those that only lack CISA's word.
        let mut unmarked = Vec::new();
        for app in &apps {
            let mut versions = Vec::new();
            let media = match self.library.media(app) {
                Ok((mut m, _)) => {
                    newest_first(app, &mut m, Some(&scan));
                    m
                }
                Err(e) if only.is_some() => return Err(e.into()),
                // What was found before stays; the library's problems tell of the folder.
                Err(_) => continue,
            };
            let latest = scan.results.iter().filter(|f| app.is(f.source, &f.id));
            for v in media
                .iter()
                .map(|(_, m)| &m.version)
                .chain(latest.filter_map(|f| f.latest.as_ref()))
            {
                if !versions.contains(v) {
                    versions.push(v.clone());
                }
            }
            let known = before.app(app).filter(|k| {
                k.at > fresh
                    && (k.problems.is_empty() || !k.unanswered)
                    && versions
                        .iter()
                        .all(|v| k.versions.iter().any(|x| x.version == *v))
            });
            match known {
                Some(k) if only.is_none() => {
                    if k.problems.iter().any(|p| p.starts_with(CISA)) {
                        unmarked.push(k);
                    }
                }
                _ => left.push((app, media, versions)),
            }
        }
        if !left.is_empty() || !unmarked.is_empty() {
            say("Asking CISA".into());
            let (attacked, silent) = match exploited(&*self.web) {
                Ok(ids) => (ids, None),
                Err(e) => (Default::default(), Some(format!("{CISA}{e}"))),
            };
            if silent.is_none() && !unmarked.is_empty() {
                self.library.update_security(|all| {
                    for a in &mut all.apps {
                        // Not one that was checked anew in the meantime.
                        let same = |k: &&AppFlaws| k.source == a.source && k.id == a.id;
                        if unmarked.iter().any(|k| same(k) && k.at == a.at) {
                            a.problems.retain(|p| !p.starts_with(CISA));
                            mark(&mut a.versions, &attacked);
                        }
                    }
                })?;
            }
            let total = left.len();
            for (i, (app, media, versions)) in left.into_iter().enumerate() {
                say(format!("Checking {} of {total}: {}", i + 1, app.name).into());
                let old = before
                    .app(app)
                    .cloned()
                    .unwrap_or_else(|| AppFlaws::new(app));
                let mut r = look(
                    &*self.web,
                    &Asked {
                        name: &app.name,
                        publisher: &app.vendor,
                        products: old.by_hand.then_some(&old.products),
                        repos: &self.repos(app, &media),
                        versions: &versions,
                        recent: &when::ago(RECENT)[..10],
                    },
                    &attacked,
                );
                if silent.is_some() {
                    still_exploited(&mut r.versions, &old);
                }
                r.keep(&old);
                let mut new = old.clone();
                new.products = r.products;
                new.candidates = r.candidates;
                new.unanswered = !r.silent.is_empty();
                new.problems = r.problems;
                new.problems.extend(silent.clone());
                new.versions = r.versions;
                put_in_order(app, &mut new, &media, Some(&scan));
                new.at = when::now();
                self.library.update_security(|all| {
                    // Somebody may have chosen in the meantime; that is checked next time.
                    let changed = all.app(app).is_some_and(|a| {
                        a.by_hand != old.by_hand || (a.by_hand && a.products != old.products)
                    });
                    if !changed {
                        all.put(new);
                    }
                })?;
            }
        }
        let (kept, unread) = self.library.apps()?;
        Ok(self.library.update_security(|all| {
            // One whose record does not read now is still kept, and so is what was chosen for it.
            if unread.is_empty() {
                all.apps
                    .retain(|a| kept.iter().any(|k| k.is(a.source, &a.id)));
            }
            if only.is_none() {
                all.at = when::now();
                all.by = when::who();
            }
        })?)
    }

    /// Keeps what NVD calls the application, for everyone who uses the library: some names,
    /// none when NVD does not have it, or nothing to have it guessed again.
    pub fn name_products(&self, app: &App, products: Option<Vec<String>>) -> Result<()> {
        let mut names: Vec<String> = Vec::new();
        for p in products.iter().flatten() {
            let p = p.trim().to_ascii_lowercase();
            if let Some(why) = product_problem(&p) {
                return Err(Error::Other(format!("{p} {why}")));
            }
            if !names.contains(&p) {
                names.push(p);
            }
        }
        self.library.update_security(|all| {
            let mut a = all.app(app).cloned().unwrap_or_else(|| AppFlaws::new(app));
            a.by_hand = products.is_some();
            a.products = names;
            // What was found was found under another name.
            a.at.clear();
            a.versions.clear();
            a.problems.clear();
            a.unanswered = false;
            all.put(a);
        })?;
        Ok(())
    }

    /// Where the source code is, by what the installer and its description say.
    fn repos(&self, app: &App, media: &[(std::path::PathBuf, Media)]) -> Vec<String> {
        let Some((dir, newest)) = media.first() else {
            return Vec::new();
        };
        let files = newest
            .files
            .iter()
            .filter(|f| f.role == Role::Installer)
            .filter_map(|f| f.url.clone());
        let mut all: Vec<String> = Vec::new();
        for url in files.chain(self.links(app, dir)) {
            all.extend(repo(&url).filter(|r| !all.contains(r)));
        }
        all.truncate(2);
        all
    }

    fn links(&self, app: &App, dir: &Path) -> Vec<String> {
        // Not "Package source": that is the packager's own.
        const OF_THE_PROGRAM: [&str; 3] = ["Homepage", "License text", "Release notes"];
        self.info(app.source, dir)
            .into_iter()
            .flat_map(|i| i.sections)
            .flat_map(|s| s.facts)
            .filter(|(name, _)| OF_THE_PROGRAM.contains(&name.as_str()))
            .map(|(_, value)| value)
            .collect()
    }
}

/// Keeps what CISA said the last time it answered.
fn still_exploited(versions: &mut [VersionFlaws], old: &AppFlaws) {
    for v in versions {
        let known = old.of(&v.version);
        for f in &mut v.flaws {
            f.exploited |= known.iter().any(|k| k.id == f.id && k.exploited);
        }
    }
}

/// Leaves out what is known of flaws, for a user who has not turned it on.
pub fn without(view: &mut LibraryView) {
    view.checked_at = None;
    for a in &mut view.apps {
        a.flaws = None;
    }
}

#[cfg(test)]
mod tests {
    use super::repo;

    #[test]
    fn a_repository_is_read_from_an_address() {
        let r = Some("https://github.com/ip7z/7zip".to_string());
        for url in [
            "https://github.com/ip7z/7zip/releases/download/26.06/7z2606-x64.msi",
            "https://github.com/ip7z/7zip.git",
            "https://github.com/ip7z/7zip#readme",
        ] {
            assert_eq!(repo(url), r, "{url}");
        }
        for url in [
            "https://7-zip.org/",
            "https://github.com/ip7z",
            "https://github.com//x",
        ] {
            assert_eq!(repo(url), None, "{url}");
        }
    }
}
